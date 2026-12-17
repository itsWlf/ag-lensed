// Input section of the sources pane (panes/sourcesPane.js): the source row, the EXR channel and camera rows, the video row, the USD stage rows, and the functions that open a plate, a video, or a stage.

import { h, iconButton, fmt, prefs, setOptions, select } from '../ui/dom.js';
import { scrub } from '../ui/scrub.js';
import { group, props } from '../ui/layout.js';
import { SOURCE_MODES } from '../../../core/rig.js';
import { pickFiles, pickPath, extension, cleanPath } from '../io/files.js';
import { decodeBitmap, decodeHdrFile, blobToCanvas } from '../io/image.js';
import { sidecar } from '../io/sidecar.js';
import { transport } from '../io/transport.js';
import { groupFrames } from '../io/sequence.js';
import { fpsFromMetadata } from '../play/schedule.js';
import { cameraLensReport } from '../../../core/usdcamera.js';
import { paraxialTrace, rigCameraSensorWidth } from '../../../core/sensor.js';
import { usdSummary, hostReadsScene } from './hostSources.js';
import { SOURCE_MODE_LABELS, modeChoice, readsScene } from './sourceChoice.js';

export const BROWSER_TYPES = ['png', 'jpg', 'jpeg', 'hdr', 'pic'];
export const EXR_TYPES = ['exr'];
// Image formats the sidecar reads with OpenImageIO and the browser does not decode: uploaded and opened as EXR files are (UPLOAD_TYPES of serve.py).
export const SIDECAR_IMAGE_TYPES = ['tif', 'tiff', 'dpx', 'webp', 'bmp', 'tga', 'gif'];
const UPLOADED_IMAGE_TYPES = [...EXR_TYPES, ...SIDECAR_IMAGE_TYPES];
export const USD_TYPES = ['usd', 'usda', 'usdc', 'usdz'];
export const VIDEO_TYPES = ['mp4', 'mov', 'mxf', 'mkv', 'webm'];
// Every type the Open button opens.
export const OPEN_TYPES = [...EXR_TYPES, ...BROWSER_TYPES, ...SIDECAR_IMAGE_TYPES, ...VIDEO_TYPES, ...USD_TYPES];
const AUTO = '';

// Builds channel triplet options from EXR channel names: groups sharing a part and layer with x y z or r g b components.
function triplets(names) {
  const groups = new Map();
  for (const name of names) {
    const slash = name.lastIndexOf('/');
    const rest = name.slice(slash + 1);
    const dot = rest.lastIndexOf('.');
    const key = name.slice(0, slash + 1) + (dot >= 0 ? rest.slice(0, dot) : '');
    const comp = (dot >= 0 ? rest.slice(dot + 1) : rest).toLowerCase();
    if (!groups.has(key)) groups.set(key, {});
    groups.get(key)[comp] = name;
  }
  const out = [];
  for (const [key, comps] of groups) {
    for (const set of [['x', 'y', 'z'], ['r', 'g', 'b'], ['red', 'green', 'blue']]) {
      if (!set.every((c) => c in comps)) continue;
      const names = set.map((c) => comps[c]);
      const suffixes = names.map((n) => n.slice(n.lastIndexOf('/') + 1).split('.').pop());
      out.push({ label: `${groupLabel(key) || 'RGB'} (${suffixes.join(', ')})`, names });
    }
  }
  return out;
}

// Readable name of a channel group key "part/layer": the part, the layer, or "part layer" when they differ.
function groupLabel(key) {
  const slash = key.lastIndexOf('/');
  const part = slash >= 0 ? key.slice(0, slash) : '';
  const layer = key.slice(slash + 1);
  if (!part) return layer;
  if (!layer || layer === part) return part;
  return `${part} ${layer}`;
}

export function baseName(path) {
  return String(path).split(/[\\/]/).pop();
}

// Adds the Input section to pane, the object the modules of the sources pane share.
// The lens match note of a USD camera, {text, warn}, from cameraLensReport against the lens efl (`report`) and against the focal length of the camera's first sample (`fitted`, for firstMm, null without one), for the rig's camera.fit.
// Fit to camera sizes the sensor from the first sample's focal length (rigCameraSensorWidth), so a constant focal length lines up whatever the lens efl, and an animated one lines up only where it equals the first sample's.
// Physical keeps the lens's own field, so the camera lines up only where its focal length is the lens efl.
export function lensNote(report, { efl, fit, fitted = null, firstMm = 0 }) {
  const parts = [];
  let warn = false;
  const f = report.focalMm;
  const toCamera = fit !== 'physical' && !!fitted && firstMm > 0;
  if (f) {
    if (report.verdict === 'animated' && toCamera) {
      const off = fitted.mismatches.length;
      parts.push(`Camera focal length animates ${fmt(f.min, 1)} to ${fmt(f.max, 1)} mm; the sensor width is fitted to the first sample's ${fmt(firstMm, 1)} mm, so ${off} samples will not line up with the CG plate.`);
      warn = off > 0;
    } else if (report.verdict === 'animated') {
      parts.push(`Camera focal length animates ${fmt(f.min, 1)} to ${fmt(f.max, 1)} mm; the lens is a ${fmt(efl, 1)} mm prime, so ${report.mismatches.length} samples will not line up with the CG plate.`);
      warn = true;
    } else if (report.verdict === 'mismatch' && toCamera) {
      parts.push(`Camera ${fmt(f.min, 1)} mm, lens ${fmt(efl, 1)} mm: sensor width fitted to the camera.`);
    } else if (report.verdict === 'mismatch') {
      parts.push(`Camera focal length ${fmt(f.min, 1)} mm differs from the lens efl ${fmt(efl, 1)} mm by ${fmt(Math.abs(report.mismatches[0].ratio - 1) * 100, 1)} percent; ghosts and the plate will not line up.`);
      warn = true;
    } else {
      parts.push(`Camera focal length ${fmt(f.min, 1)} mm matches the lens.`);
    }
  }
  const z = report.focusMm;
  if (z) parts.push(z.animated ? `Focus animates ${fmt(z.min / 1000, 2)} to ${fmt(z.max / 1000, 2)} m; the rig keeps one focus distance.` : `Focus ${fmt(z.min / 1000, 2)} m applied to sensor.focusDistanceMm.`);
  return { text: parts.join(' '), warn };
}

export function installInput(pane, app) {
  Object.assign(pane, {
    applyLensFit, note, openPicked, openFiles, openFile, decodeBrowserFile, requireSidecar, clearPlate, clearInputs, colorspaceOf, sceneInputs, openSceneInputs, openUsdPath, loadExrPreview,
    showUsedChannels, usdSettings, usdSourceDetails, syncRows, labelInputs,
  });

  // Whether the rig's Sources choice (sources.mode) reads a USD stage: 3D or Plate + 3D.
  const readsStage = () => readsScene(modeChoice(app.rig?.sources.mode));

  // Source row: the path on disk of an image, an EXR sequence, or a video, read by the sidecar.
  // The sidecar reads the path as a plate or as a sequence: a numbered frame file or a pattern opens its sequence, and a video opens as its frames (loadSource).
  // The last plate path is stored under the preference key sources.exrPath.
  const sourcePath = h('input', { type: 'text', spellcheck: false, placeholder: 'source path', doc: 'src.input.path', value: prefs.get('sources.exrPath', '') });
  // The path of the open plate, sequence, or video as the source path field showed it, which a path that cannot be read puts back.
  let openedSource = sourcePath.value;
  sourcePath.addEventListener('keydown', (e) => { if (e.key === 'Enter') loadSource(cleanPath(sourcePath.value)); });
  const sourceRow = h('div', { class: 'row nowrap' },
    h('span', { class: 'label' }, 'source'), sourcePath,
    iconButton('folder', '', () => browse('source'), { doc: 'src.input.browse' }),
    iconButton('load', '', () => loadSource(cleanPath(sourcePath.value)), { doc: 'src.input.load' }));

  // EXR channel pickers.
  const posSel = h('select', { doc: 'src.input.position' });
  const colSel = h('select', { doc: 'src.input.color' });
  const presetSel = h('select', { doc: 'src.input.engine' });
  presetSel.addEventListener('change', () => {
    prefs.set('sources.preset', presetSel.value);
    pane.scheduleExtract(0);
  });
  const chanRow = h('div', { class: 'row hidden' },
    h('span', { class: 'label' }, 'engine'), presetSel,
    h('span', { class: 'label' }, 'position'), posSel,
    h('span', { class: 'label' }, 'color'), colSel,
    h('span', { class: 'grow' }),
    iconButton('extract', '', () => pane.scheduleExtract(0), { doc: 'src.input.extract' }));
  posSel.addEventListener('change', () => { exr.position = posSel.value ? JSON.parse(posSel.value) : null; pane.scheduleExtract(0); });
  colSel.addEventListener('change', () => {
    exr.color = colSel.value ? JSON.parse(colSel.value) : null;
    loadExrPreview();
    pane.scheduleExtract(0);
  });

  // Camera row, shown in position mode: the camera to world matrix when the EXR header has none.
  const cameraText = h('input', {
    type: 'text', spellcheck: false, value: prefs.get('sources.cameraToWorld', ''),
    placeholder: 'camera to world', doc: 'src.input.cameraToWorld',
  });
  cameraText.addEventListener('change', () => {
    prefs.set('sources.cameraToWorld', cameraText.value);
    pane.scheduleExtract(0);
  });
  const cameraRow = h('div', { class: 'row nowrap hidden' }, h('span', { class: 'label' }, 'camera'), cameraText,
    iconButton('camera', '', () => cameraFromUsd(), { doc: 'src.input.cameraFromUsd' }));

  // USD row: path, a Scan action that lists the stage's cameras and lights (sidecar.usdInventory), and Extract.
  const usdPath = h('input', { type: 'text', spellcheck: false, placeholder: 'USD path', doc: 'sources.usd.path', value: prefs.get('sources.usdPath', '') });
  const usdRow = h('div', { class: 'row nowrap hidden' }, h('span', { class: 'label' }, 'USD'), usdPath,
    iconButton('folder', '', () => browse('usd'), { doc: 'src.input.usdBrowse' }),
    iconButton('list', '', () => scanUsd(), { doc: 'src.input.usdScan' }),
    iconButton('extract', '', () => extractUsd(), { doc: 'src.input.usdExtract' }));

  // The lens fit choices (camera.fit): the lens mapped to a 3D camera's field, or the physical sensor.
  const FIT_OPTIONS = [['camera', 'Fit to camera'], ['physical', 'Physical']];
  // Sets camera.fit and sensor.width for a camera of horizontal aperture apertureMm and focal length focalMm, with the plate's frame kept.
  function setLensFit(fit, apertureMm, focalMm) {
    app.edit((d) => {
      d.camera.fit = fit;
      if (apertureMm > 0) d.sensor.width = rigCameraSensorWidth({ ...app.rig, camera: { ...app.rig.camera, fit } }, apertureMm, focalMm || 0);
    }, 'camera.fit, sensor.width');
    app.syncPlateHeight?.();
  }

  // Sets camera.fit and sizes the sensor from the camera again: the host's 3D camera, or the chosen USD camera of a scanned stage; with neither it sets the field alone.
  // The rig panel's lens fit calls it too (app.applyLensFit).
  function applyLensFit(fit) {
    const camera = pane.host && hostReadsScene(pane.hostKind) ? pane.host.sceneLights?.camera : null;
    if (camera?.horizontalApertureMm > 0) setLensFit(fit, camera.horizontalApertureMm, camera.focalLengthMm);
    else if (!pane.host && usdInventory?.cameras?.length) {
      app.edit((d) => { d.camera.fit = fit; }, 'camera.fit');
      matchCameraToRig(usdSettings().camera);
    } else app.edit((d) => { d.camera.fit = fit; }, 'camera.fit');
  }
  app.applyLensFit = applyLensFit;

  // The sensor a 3D camera gives a normalized rig under its lens fit: {width} from the host's 3D camera, {width, height} from the chosen camera of a scanned USD stage while sources are USD, or null with neither.
  // Loading a lens from the library calls it (app.cameraSensor) with the rig of the new lens, so the flare stays where the camera puts the lights without choosing the lens fit again.
  app.cameraSensor = (rig) => {
    const hostCamera = pane.host && hostReadsScene(pane.hostKind) ? pane.host.sceneLights?.camera : null;
    if (hostCamera?.horizontalApertureMm > 0) return { width: rigCameraSensorWidth(rig, hostCamera.horizontalApertureMm, hostCamera.focalLengthMm || 0) };
    if (pane.host || !readsStage() || !usdInventory?.cameras?.length) return null;
    const camera = usdInventory.cameras.find((c) => c.path === (usdSettings().camera || usdInventory.cameras[0]?.path));
    const cam = camera?.samples?.[0];
    if (!(cam?.horizontalApertureMm > 0)) return null;
    return { width: rigCameraSensorWidth(rig, cam.horizontalApertureMm, cam.focalLengthMm || 0), height: cam.verticalApertureMm };
  };

  const usdFitSel = select(FIT_OPTIONS, app.doc.camera?.fit || 'camera', applyLensFit, { doc: 'src.input.lensFit' });

  // Camera dropdown: drives the rig's sensor and focal length match and the emitter directions. sources.usd.camera in the rig.
  const usdCameraSel = select([['', 'first camera']], '', (v) => {
    app.edit((d) => { d.sources.usd.camera = v || null; }, 'sources.usd.camera');
    matchCameraToRig(v);
    extractUsd();
  }, { doc: 'sources.usd.camera' });
  const usdCameraRow = h('div', { class: 'row hidden' }, h('span', { class: 'label' }, 'camera'), usdCameraSel, usdFitSel, h('span', { class: 'grow' }),
    h('span', { class: 'label dim' }, 'dome'),
    h('input', {
      type: 'checkbox', doc: 'sources.usd.includeDome',
      checked: !!app.doc.sources.usd?.includeDome,
      onchange: (e) => { app.edit((d) => { d.sources.usd.includeDome = e.target.checked; }, 'sources.usd.includeDome'); extractUsd(); },
    }));

  // Occlusion row: whether the stage's meshes hide lights (sources.usd.occlusion), and the prim path patterns of meshes that do not block (sources.usd.occlusionIgnore), labeled as the Nuke node's knobs.
  const usdOcclusionOn = h('input', {
    type: 'checkbox', doc: 'sources.usd.occlusion', 'aria-label': 'Occlusion',
    checked: app.doc.sources.usd?.occlusion !== false,
    onchange: (e) => { app.edit((d) => { d.sources.usd.occlusion = e.target.checked; }, 'sources.usd.occlusion'); extractUsd(); },
  });
  const usdOcclusionIgnore = h('input', {
    type: 'text', spellcheck: false, doc: 'sources.usd.occlusionIgnore', 'aria-label': 'Ignore',
    value: app.doc.sources.usd?.occlusionIgnore ?? '',
    onchange: (e) => { app.edit((d) => { d.sources.usd.occlusionIgnore = e.target.value.trim(); }, 'sources.usd.occlusionIgnore'); extractUsd(); },
  });
  const usdOcclusionRow = h('div', { class: 'row hidden' }, h('span', { class: 'label' }, 'Occlusion'), usdOcclusionOn,
    h('span', { class: 'label dim' }, 'Ignore'), usdOcclusionIgnore);

  // Shows the rig's occlusion settings in the occlusion row; the Ignore field keeps what is being typed into it.
  function syncOcclusion() {
    const usd = app.doc.sources.usd || {};
    usdOcclusionOn.checked = usd.occlusion !== false;
    if (document.activeElement !== usdOcclusionIgnore) usdOcclusionIgnore.value = usd.occlusionIgnore ?? '';
  }

  // Lens match note: how the chosen camera's authored focal length and focus compare with the rig's lens (core/usdcamera.js).
  const usdLensNote = h('div', { class: 'row dim hidden', style: { whiteSpace: 'normal' } });

  // Frame row: a time code slider for an animated stage, shown once a scan reports an authored frame range.
  const usdFrameField = scrub({
    value: 0, integer: false, step: 1, digits: 2, doc: 'sources.usd.frame',
    onChange: (v) => {
      if (app.sequence?.kind === 'usd') {
        app.setFrame(v);
        return;
      }
      app.edit((d) => { d.sources.usd.frame = v; }, 'sources.usd.frame');
      extractUsd();
    },
  });
  // Over a plate sequence the stage is read at each frame's number, and syncRows hides the frame row.
  const usdFrameRange = h('span', { class: 'num dim', style: { whiteSpace: 'nowrap' } });
  const usdFrameRow = h('div', { class: 'row hidden' }, h('span', { class: 'label' }, 'USD frame'), usdFrameField.el, usdFrameRange);

  // Light list toolbar: filter by type, select all or none.
  let usdTypeFilter = '';
  const usdTypeSel = select([['', 'all types']], '', (v) => { usdTypeFilter = v; renderUsdLights(); }, { doc: 'src.input.lightType' });
  const usdLightsBox = h('div', { class: 'usd-lights' });
  const usdLightsRow = h('div', { class: 'row hidden' }, h('span', { class: 'label' }, 'lights'), usdTypeSel,
    iconButton('eye', '', () => selectAllUsdLights(true), { doc: 'src.input.lightsOn' }),
    iconButton('eyeOff', '', () => selectAllUsdLights(false), { doc: 'src.input.lightsOff' }));
  const usdLightsListRow = h('div', { class: 'row hidden', style: { maxHeight: '160px', overflowY: 'auto', alignItems: 'flex-start' } }, usdLightsBox);

  // Meshes and xforms that are not lights: off until switched on, then read as sources (sources.usd.lights[path].enabled true).
  let usdSourceFilter = '';
  const usdSourcesBox = h('div', { class: 'usd-lights' });
  const usdSourceFilterInput = h('input', {
    type: 'text', spellcheck: false, placeholder: 'filter', doc: 'src.input.meshFilter',
    oninput: (e) => { usdSourceFilter = e.target.value.trim().toLowerCase(); renderUsdSources(); },
  });
  const usdSourcesRow = h('div', { class: 'row hidden' },
    h('span', { class: 'label' }, 'meshes'), usdSourceFilterInput);
  const usdSourcesListRow = h('div', { class: 'row hidden', style: { maxHeight: '160px', overflowY: 'auto', alignItems: 'flex-start' } }, usdSourcesBox);

  // Video row, shown while the open source is a video: its size, frame rate, frame count, and pixel format, and the color space its frames are read from (video.py, color.py).
  const videoInfoLabel = h('span', { class: 'dim', style: { overflow: 'hidden', textOverflow: 'ellipsis', minWidth: '0' } });
  const videoColorSel = h('select', { doc: 'src.input.videoSpace', onchange: () => reopenVideo() });
  const videoOptsRow = h('div', { class: 'row hidden' },
    videoInfoLabel,
    h('span', { class: 'grow' }),
    h('span', { class: 'label' }, 'space'), videoColorSel);

  const noteRow = h('div', { class: 'row hidden' }, h('span', { class: 'dim' }));

  // The Sources choice (sources.mode): Plate, Position, 3D, or Plate + 3D (sourceChoice.js).
  // Choosing 3D or Plate + 3D reads the stage in the USD row when none is open.
  const modeSel = select(SOURCE_MODES.map((m) => [m, SOURCE_MODE_LABELS[m]]), app.doc.sources.mode, (v) => {
    app.edit((d) => { d.sources.mode = v; }, 'sources.mode');
    if (readsStage() && !pane.stage && cleanPath(usdPath.value)) extractUsd();
  }, { doc: 'sources.mode' });
  // sources.plateSqueeze: whether the plate is as the anamorphic lens recorded it or already stretched by the squeeze; the sensor height follows (app.syncPlateHeight).
  const plateSqueezeSel = select([['desqueezed', 'spherical or desqueezed'], ['squeezed', 'squeezed anamorphic']], app.doc.sources.plateSqueeze, (v) => {
    app.edit((d) => { d.sources.plateSqueeze = v; }, 'sources.plateSqueeze');
    app.syncPlateHeight();
  }, { doc: 'sources.plateSqueeze' });
  const inputGroup = group('src.input', 'Input');
  inputGroup.body.append(props([['sources', modeSel], ['plate', plateSqueezeSel]]), h('div', { class: 'sources-rows' },
    sourceRow, videoOptsRow, chanRow, cameraRow, usdRow, usdCameraRow, usdOcclusionRow, usdLensNote, usdFrameRow, usdLightsRow, usdLightsListRow, usdSourcesRow, usdSourcesListRow,
    noteRow));
  // inputSpace is the color space a video is read from (an id of sidecar.colorspaces), null for an image.
  const exr = { path: '', info: null, position: null, color: null, used: null, colorspace: null, inputSpace: null };
  // The last USD inventory scan: {path, frameRange, metersPerUnit, upAxis, cameras, lights}, or null before the first scan.
  let usdInventory = null;

  function note(text) {
    noteRow.firstChild.textContent = text || '';
    noteRow.classList.toggle('hidden', !text);
  }

  // Plates.

  // In a host window the inputs are what is plugged into the node: no file is opened.
  function refuseInHost(name) {
    if (!pane.host) return false;
    app.status(`${name ? name + ': ' : ''}the sources come from ${pane.host.node || 'the node'} in ${pane.host.host}; files open in the standalone app`, true);
    return true;
  }

  // Opens a file the user chooses: by its path from the shell's dialog, or as a File from the browser's picker.
  // The web view of macOS converts an EXR chosen in its picker to a PNG, so the shell does not use the picker.
  async function openPicked() {
    if (refuseInHost('')) return;
    if (transport.kind === 'native') {
      try {
        app.status('Waiting for the file dialog');
        const path = await pickPath('Images, video, and USD', OPEN_TYPES);
        if (!path) app.status('No file chosen');
        else if (USD_TYPES.includes(extension(path))) await chooseUsd(path);
        else await loadSource(path);
      } catch (err) {
        app.status(err?.message || String(err), true);
      }
      return;
    }
    const files = await pickFiles('.png,.jpg,.jpeg,.hdr,.pic,.exr,.tif,.tiff,.dpx,.webp,.bmp,.tga,.gif,.usd,.usda,.usdc,.usdz,.mp4,.mov,.mxf,.mkv,.webm,image/png,image/jpeg');
    if (files.length) await openFiles(files);
  }

  // Opens chosen files: EXR and the other images of SIDECAR_IMAGE_TYPES, USD, and video files are uploaded to the sidecar and opened from there, numbered browser images form a sequence, and a single image opens as a plate.
  // A USD stage chosen with EXR frames opens over them.
  async function openFiles(files) {
    if (refuseInHost(files[0]?.name || '')) return;
    const exrs = files.filter((f) => UPLOADED_IMAGE_TYPES.includes(extension(f.name)));
    const usds = files.filter((f) => USD_TYPES.includes(extension(f.name)));
    const videos = files.filter((f) => VIDEO_TYPES.includes(extension(f.name)));
    const images = files.filter((f) => BROWSER_TYPES.includes(extension(f.name)));
    if (exrs.length) {
      await uploadExrs(exrs);
      // A stage chosen with the frames opens over them.
      if (usds.length) await uploadUsd(usds[0]);
      return;
    }
    if (usds.length) {
      await uploadUsd(usds[0]);
      return;
    }
    if (videos.length) {
      await uploadVideo(videos[0]);
      return;
    }
    if (!images.length) return;
    const { sequences, singles } = groupFrames(images);
    if (sequences.length) {
      pane.openBrowserSequence(sequences[0]);
      const ignored = images.length - sequences[0].frames.length;
      if (ignored) note(`Opened the sequence ${sequences[0].name}; ${ignored} other files were not opened.`);
      return;
    }
    await openFile(singles[singles.length - 1]);
  }

  async function openFile(file) {
    if (refuseInHost(file.name)) return;
    const ext = extension(file.name);
    if (UPLOADED_IMAGE_TYPES.includes(ext)) return uploadExrs([file]);
    if (USD_TYPES.includes(ext)) return uploadUsd(file);
    if (VIDEO_TYPES.includes(ext)) return uploadVideo(file);
    try {
      app.status(`Decoding ${file.name}`);
      const image = await decodeBrowserFile(file);
      setPlate({ name: file.name, kind: 'browser', ...image });
      app.status(`Opened plate ${file.name}, ${image.width} x ${image.height}`);
    } catch (err) {
      app.status(`${file.name}: ${err.message}`, true);
    }
  }

  async function decodeBrowserFile(file) {
    const ext = extension(file.name);
    return ext === 'hdr' || ext === 'pic' ? decodeHdrFile(await file.arrayBuffer()) : decodeBitmap(file);
  }

  function requireSidecar(what) {
    if (sidecar.available) return true;
    // A copy of the app without serve.py (the web version) opens browser images only.
    if (!sidecar.server) {
      app.status(`${what} opens in the desktop app; the web version opens PNG, JPEG, and HDR plates`, true);
      note(`${what} opens in the desktop app. The web version opens PNG, JPEG, and Radiance HDR plates.`);
      return false;
    }
    app.status(`${what} needs the sidecar, which is not running`, true);
    note(`${what} is read by the sidecar, which is not running. Start serve.py to open it.`);
    return false;
  }

  // Uploads EXR files, or images of SIDECAR_IMAGE_TYPES, to the sidecar's plates folder and opens the first; several numbered frames open as a sequence.
  async function uploadExrs(files) {
    if (!requireSidecar(extension(files[0].name).toUpperCase())) return;
    const sorted = [...files].sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }));
    let first = null;
    try {
      for (let i = 0; i < sorted.length; i++) {
        app.status(`Uploading ${sorted[i].name} to the sidecar (${i + 1} of ${sorted.length})`);
        const stored = await sidecar.upload(sorted[i]);
        if (!first) first = stored.path;
      }
    } catch (err) {
      app.status(err.message, true);
      return;
    }
    sourcePath.value = first;
    await openExr(first);
  }

  async function uploadUsd(file) {
    if (!requireSidecar('USD')) return;
    try {
      app.status(`Uploading ${file.name} to the sidecar`);
      const stored = await sidecar.upload(file);
      usdPath.value = stored.path;
      usdRow.classList.remove('hidden');
      if (readsStage()) await extractUsd();
      else {
        app.status(`Uploaded ${file.name}`);
        note(`${file.name} is stored at ${stored.path}. Set Sources to 3D or Plate + 3D to read it. A stage that references other files by relative path needs Browse instead.`);
      }
    } catch (err) {
      app.status(err.message, true);
    }
  }

  // Loads the path in the source row as a plate or a sequence (openExr).
  async function loadSource(path) {
    if (!path) return;
    await openExr(path);
  }

  // Puts a USD stage in the USD row and reads it when Sources reads a stage.
  async function chooseUsd(path) {
    usdPath.value = path;
    usdRow.classList.remove('hidden');
    if (readsStage()) {
      await extractUsd();
      return;
    }
    app.status(`Chose ${path}`);
    note(`Set Sources to 3D or Plate + 3D to read ${path}.`);
  }

  // Opens the server's file dialog: kind "source" for the source row (images and videos), "usd" for the USD row.
  async function browse(kind) {
    if (!requireSidecar(kind === 'source' ? 'A source file' : kind.toUpperCase())) return;
    try {
      app.status(transport.kind === 'native' ? 'Waiting for the file dialog' : 'Waiting for the file dialog on the machine running serve.py');
      const path = await sidecar.browse(kind);
      if (!path) {
        app.status('No file chosen');
        return;
      }
      if (kind === 'source') {
        sourcePath.value = path;
        await loadSource(path);
      } else {
        usdPath.value = path;
        await extractUsd();
      }
    } catch (err) {
      app.status(err.message, true);
    }
  }

  // Video.

  async function uploadVideo(file) {
    if (!requireSidecar('Video')) return;
    try {
      app.status(`Uploading ${file.name} to the sidecar`);
      const stored = await sidecar.upload(file);
      sourcePath.value = stored.path;
      await openExr(stored.path);
    } catch (err) {
      app.status(err.message, true);
    }
  }

  function colorLabel(id) {
    return sidecar.colorspaces.find((s) => s.id === id)?.label || id;
  }

  // Fills the video row from a frame's info (info.video, the sidecar's probe of the file) and shows it, or hides it for any other source.
  function showVideo(info) {
    const v = info?.video;
    videoOptsRow.classList.toggle('hidden', !v);
    if (!v) return;
    setOptions(videoColorSel, sidecar.colorspaces.map((s) => [s.id, s.label]), v.inputSpace);
    const tagged = v.colorspaceHint ? `, tagged ${colorLabel(v.colorspaceHint)}` : '';
    videoInfoLabel.textContent = `${v.width} x ${v.height}, ${fmt(v.fps || 0, 2)} fps, ${v.frames} frames, ${v.bitsPerComponent}-bit ${v.pixelFormat || ''}${tagged}`;
  }

  // Reads the open video again from the color space chosen in the video row, at the current frame.
  async function reopenVideo() {
    if (!exr.info?.video || !exr.path) return;
    await openExr(exr.path, null, videoColorSel.value || null, app.sequence ? app.frame : null);
  }

  // Opens a single plate, or with null closes the plate or sequence; an open stage stays open, and over a plate it is read at sources.usd.frame (readStage).
  function setPlate(plate) {
    note('');
    exr.info = null;
    chanRow.classList.add('hidden');
    videoOptsRow.classList.add('hidden');
    if (app.sequence) app.setSequence(null);
    pane.showSequenceRows(false);
    pane.extractSig = '';
    app.setPlate(plate);
    labelInputs(plate ? plate.name : '', plate?.path || plate?.name || '');
    if (plate) pane.scheduleExtract(0);
    else pane.setInputEmitters([]);
    // The lights of a stage that played as its own sequence, or that was read at another frame, are read again for the plate.
    if (plate && pane.stage && readsStage()) readStage(pane.stage.path);
    syncRows();
  }

  // Shows the open plate or sequence and the open stage in the pane header: "night.%04d.exr, attic_night.usda".
  // `name` and `title` are the plate's or sequence's, empty without one; with neither a plate nor a stage the header reads "no plate".
  function labelInputs(name, title = name) {
    const stage = pane.stage ? baseName(pane.stage.path) : '';
    pane.fileLabel.textContent = [name, stage].filter(Boolean).join(', ') || 'no plate';
    pane.fileLabel.title = [title, pane.stage?.path].filter(Boolean).join(', ');
  }

  // The name and path of the open plate or plate sequence, empty strings without one.
  function plateLabel() {
    if (app.sequence && app.sequence.kind !== 'usd') return [app.sequence.name, app.sequence.pattern || app.sequence.name];
    return app.plate ? [app.plate.name, app.plate.path || app.plate.name] : ['', ''];
  }

  // Closes the plate, sequence, or video and the USD stage (the header's Clear).
  function clearPlate() {
    closeStage();
    setPlate(null);
  }

  // Closes the open USD stage: its lights are no longer read or emitted; the rig's sources.usd keeps the path and the choices.
  function closeStage() {
    pane.stage = null;
    pane.stageList = [];
    if (app.sequence?.kind === 'usd') {
      app.setSequence(null);
      pane.showSequenceRows(false);
      app.setPlate(null);
    }
  }

  // colorspace, from a scene's inputs, names the plate's primaries over its header (a host link writes the space its frame is in); any other open reads the header.
  // A video opens as the sequence of its frames: inputSpace names the color space it is encoded in (a scene's inputs or the video row's choice; without it the sidecar reads the file's color tags), and `at` the frame to open it on.
  // A path that cannot be read leaves the open plate or sequence, its color settings, and the source path field as they were.
  async function openExr(path, colorspace = null, inputSpace = null, at = null) {
    if (!path) return;
    const kept = { colorspace: exr.colorspace, inputSpace: exr.inputSpace };
    exr.colorspace = colorspace;
    exr.inputSpace = inputSpace;
    if (!requireSidecar('EXR')) return;
    if (sourcePath.value !== path) sourcePath.value = path;
    try {
      app.status(`Reading ${path}`);
      let found = null;
      try {
        found = await sidecar.sequence(path);
      } catch {
        found = null;
      }
      const isSequence = found && found.count > 1;
      const frameNo = isSequence ? (found.frames.includes(at) ? at : found.frame ?? found.first) : null;
      const target = isSequence ? found.pattern : path;
      const info = await sidecar.exrInfo(target, frameNo, exr.inputSpace);
      exr.inputSpace = info.video?.inputSpace || null;
      notePixelAspect(info);
      const options = triplets(info.channels || []);
      const fill = (sel, current) => {
        const opts = [[AUTO, 'sidecar guess'], ...options.map((t) => [JSON.stringify(t.names), t.label])];
        setOptions(sel, opts, current ? JSON.stringify(current) : AUTO);
      };
      exr.position = null;
      exr.color = null;
      exr.used = null;
      fill(posSel, null);
      fill(colSel, null);
      if (isSequence) {
        note('');
        if (app.sequence) app.setSequence(null);
        app.setPlate(null);
        exr.path = found.pattern;
        exr.info = info;
        chanRow.classList.remove('hidden');
        showVideo(info);
        pane.startSequence({
          kind: 'exr', name: baseName(found.pattern), pattern: found.pattern, frames: found.frames, width: info.width, height: info.height,
          fps: fpsFromMetadata(info.metadata), video: !!info.video,
        }, frameNo);
        openedSource = path;
        prefs.set('sources.exrPath', path);
        noteColorspace(info);
        return;
      }
      openedSource = path;
      prefs.set('sources.exrPath', path);
      exr.path = info.path || path;
      setPlate({ name: baseName(exr.path), kind: 'exr', path: exr.path, width: info.width, height: info.height, display: null, colorspace: colorspaceOf(info), inputSpace: exr.inputSpace, video: !!info.video });
      exr.info = info;
      chanRow.classList.remove('hidden');
      showVideo(info);
      noteColorspace(info);
      await loadExrPreview();
    } catch (err) {
      Object.assign(exr, kept);
      sourcePath.value = openedSource;
      app.status(err.message, true);
    }
  }

  // The colorspace the sidecar converts the EXR from: the scene's colorspace, then the hint read from its header, or rec709 when it has neither.
  function colorspaceOf(info) {
    return exr.colorspace || info?.colorspace?.colorspace || null;
  }

  // A scene's inputs (core/scene.js): the plate, sequence, or video the sidecar reads, by path, or null.
  // A video is a sequence whose pattern is its path, with the color space it is read from as inputSpace.
  // Only a file the sidecar reads can be named by a path; a browser decoded file or a USD stage has no reopenable path recorded here, so saving a scene with one of those loaded carries inputs: null.
  // The depth layers (app.depth) go with them as inputs.depth.
  function sceneInputs() {
    const plate = plateInputs();
    if (!app.depth) return plate;
    return { ...(plate || {}), depth: structuredClone(app.depth) };
  }

  function plateInputs() {
    if (!exr.path) return null;
    const colorspace = colorspaceOf(exr.info) || undefined;
    const inputSpace = exr.inputSpace || undefined;
    const reading = readingSettings();
    if (app.sequence?.kind === 'exr') {
      return { sequence: { pattern: app.sequence.pattern, first: app.sequence.frames[0], last: app.sequence.frames.at(-1), colorspace, inputSpace, ...reading } };
    }
    if (!app.sequence && app.plate?.kind === 'exr') {
      return { plate: { path: exr.path, colorspace, inputSpace, ...reading } };
    }
    return null;
  }

  // The reading settings a scene keeps with its plate or sequence (docs/SCENE.md): the channel preset, the position and color channels chosen over the sidecar's guess, and the camera to world matrix of position mode.
  function readingSettings() {
    const out = {};
    if (presetSel.value) out.engine = presetSel.value;
    if (exr.position) out.position = exr.position.slice();
    if (exr.color) out.color = exr.color.slice();
    if (app.rig?.sources.mode === 'position' && cameraText.value.trim()) out.cameraToWorld = cameraText.value.trim();
    return out;
  }

  // Puts a scene's reading settings back after its plate or sequence has opened; a channel the file does not have keeps the sidecar's guess.
  function applyReading(part) {
    const has = (sel, value) => [...sel.options].some((o) => o.value === value);
    if (typeof part.engine === 'string' && has(presetSel, part.engine)) {
      presetSel.value = part.engine;
      prefs.set('sources.preset', part.engine);
    }
    for (const [key, sel] of [['position', posSel], ['color', colSel]]) {
      const value = Array.isArray(part[key]) ? JSON.stringify(part[key]) : null;
      if (value && has(sel, value)) {
        exr[key] = part[key].slice();
        sel.value = value;
      }
    }
    if (typeof part.cameraToWorld === 'string') {
      cameraText.value = part.cameraToWorld;
      prefs.set('sources.cameraToWorld', part.cameraToWorld);
    }
    syncRows();
  }

  // Reopens a scene's inputs (the opposite of sceneInputs); does nothing for inputs: null.
  // depth false leaves the depth layers as they are, and usd false leaves the USD stage of the rig unread.
  async function openSceneInputs(inputs, { depth = true, usd = true } = {}) {
    if (depth) app.setDepth(inputs?.depth || null);
    const part = inputs?.plate || inputs?.sequence || null;
    if (inputs?.plate) await openExr(inputs.plate.path, inputs.plate.colorspace || null, inputs.plate.inputSpace || null);
    else if (inputs?.sequence) await openExr(inputs.sequence.pattern, inputs.sequence.colorspace || null, inputs.sequence.inputSpace || null);
    if (part && exr.info) {
      applyReading(part);
      if (exr.color) await loadExrPreview();
      pane.scheduleExtract(0);
    }
    // The stage opens over the plate or sequence just opened, so a scene with both reopens both.
    const stage = app.rig?.sources.usd?.path;
    if (usd && !pane.host && readsStage() && stage) await openUsdPath(stage);
  }

  // Shows a USD stage path in the USD row and reads its sources, as Extract does.
  async function openUsdPath(path) {
    usdPath.value = path;
    await extractUsd();
  }

  // Closes the plate, sequence, or video, the USD stage, and the depth layers, for a new or an opened scene.
  function clearInputs() {
    exr.path = '';
    exr.info = null;
    exr.colorspace = null;
    exr.inputSpace = null;
    exr.position = null;
    exr.color = null;
    clearPlate();
    app.setDepth(null);
  }

  function noteColorspace(info) {
    syncRows();
    const hint = info?.colorspace;
    if (exr.colorspace) note(`Color read as ${exr.colorspace}, as the scene names it, and converted to Rec. 709.`);
    else note(hint ? `Color read as ${hint.colorspace} (header attribute ${hint.attribute}) and converted to Rec. 709.` : '');
  }

  async function loadExrPreview(frameNo = app.sequence ? app.frame : null) {
    if (!exr.info) return;
    try {
      const blob = await sidecar.exrPreview(exr.path, exr.color || exr.used?.color || null, 0, 2048, frameNo, colorspaceOf(exr.info), exr.inputSpace);
      const display = await blobToCanvas(blob);
      const plate = app.plate;
      if (plate?.path === exr.path && (frameNo === null || plate.frame === frameNo)) {
        plate.display = display;
        pane.draw();
      }
    } catch (err) {
      app.status(err.message, true);
    }
  }

  // Shows the channels the sidecar used in the pickers, so the guess is visible and editable.
  function showUsedChannels(used) {
    exr.used = used;
    const label = (names) => (names ? names.join(' ') : 'none');
    if (!exr.position) posSel.options[0].textContent = used?.position ? 'guess: ' + label(used.position) : 'sidecar guess';
    if (!exr.color) colSel.options[0].textContent = used?.color ? 'guess: ' + label(used.color) : 'sidecar guess';
  }

  async function cameraFromUsd() {
    if (!requireSidecar('USD')) return;
    try {
      const path = cleanPath(usdPath.value) || await sidecar.browse('usd');
      if (!path) return;
      const res = await sidecar.usdCamera(path, app.doc.sources.usd?.camera || null, undefined, app.doc.camera?.sceneUnitToMm);
      cameraText.value = res.camera.cameraToWorld.map((v) => Number(Number(v).toPrecision(12))).join(' ');
      prefs.set('sources.cameraToWorld', cameraText.value);
      note(`Camera ${res.camera.path} from ${baseName(path)}. Positions are scaled by camera.sceneUnitToMm; the stage has ${res.metersPerUnit} meters per unit.`);
      pane.scheduleExtract(0);
    } catch (err) {
      app.status(err.message, true);
    }
  }

  // An EXR whose pixel aspect is above 1 stores its pixels squeezed, so it sets sources.plateSqueeze to "squeezed" before the plate sets the frame.
  // A pixel aspect of 1 says nothing, since raw anamorphic frames are often written with square pixels, so the setting is left as it is.
  function notePixelAspect(info) {
    const meta = info.metadata || {};
    const par = Number(info.camera?.pixelAspect ?? meta.PixelAspectRatio ?? meta.pixelAspectRatio ?? meta.pixelAspect);
    if (!(par > 1.01) || app.doc.sources.plateSqueeze === 'squeezed') return;
    app.edit((d) => { d.sources.plateSqueeze = 'squeezed'; }, 'sources.plateSqueeze (EXR pixel aspect)');
    app.status(`${baseName(info.path || '')}: pixel aspect ${fmt(par, 3)}, plate set to squeezed`);
  }

  // The rig document's camera prim, lights selection, includeDome, and frame: the only place this state lives (sources.usd).
  function usdSettings() {
    const usd = app.rig.sources.usd || {};
    return { camera: usd.camera || null, lights: usd.lights || {}, includeDome: !!usd.includeDome, frame: usd.frame };
  }

  // Lists the stage's cameras and lights (sidecar.usdInventory) and fills the camera dropdown, the frame row, and the light list.
  // Extraction does not depend on a scan: usdEmitters reads the stage itself, this only drives the UI.
  async function scanUsd() {
    const path = cleanPath(usdPath.value);
    if (!path) return;
    if (!requireSidecar('USD')) return;
    try {
      app.status(`Scanning ${baseName(path)}`);
      showInventory({ path, ...(await sidecar.usdInventory(path, app.doc.camera?.sceneUnitToMm)) });
    } catch (err) {
      usdInventory = null;
      app.status(err.message, true);
    }
  }

  // Reads a stage that is not open: its inventory, then the emitters of the frame it opens on, and only then shows it.
  // A stage that cannot be read leaves the open stage, its sources, the rig's sources.usd.path, and the USD path field as they were, as a plate that cannot be read leaves the open plate.
  // Returns the emitters read, or null when the stage could not be read.
  async function openStage(path) {
    const { camera, lights, includeDome, frame } = usdSettings();
    try {
      app.status(`Scanning ${baseName(path)}`);
      const inventory = { path, ...(await sidecar.usdInventory(path, app.doc.camera?.sceneUnitToMm)) };
      const range = inventory.frameRange;
      const time = typeof frame === 'number' ? frame : range ? Math.ceil(range.start) : undefined;
      const res = await sidecar.usdEmitters(path, app.rig, camera, { lights, includeDome, time });
      showInventory(inventory);
      return res;
    } catch (err) {
      usdPath.value = usdInventory?.path ?? app.rig.sources.usd?.path ?? '';
      app.status(err.message, true);
      return null;
    }
  }

  // Makes a scanned inventory the stage's: fills the camera dropdown, the lens note, the frame row, and the light and mesh lists.
  function showInventory(inventory) {
    const path = inventory.path;
    usdInventory = inventory;
    renderUsdCameras();
    const scanned = usdInventory.cameras.find((c) => c.path === usdSettings().camera) || usdInventory.cameras[0];
    if (scanned) showLensNote(scanned);
    renderUsdFrameRow();
    renderUsdLights();
    renderUsdSources();
    const hasSources = usdInventory.sources?.length > 0;
    usdSourcesRow.classList.toggle('hidden', !hasSources);
    usdSourcesListRow.classList.toggle('hidden', !hasSources);
    app.status(`${baseName(path)}: ${usdInventory.cameras.length} cameras, ${usdInventory.lights.length} lights`);
  }

  function renderUsdCameras() {
    const cameras = usdInventory?.cameras || [];
    const current = usdSettings().camera || '';
    setOptions(usdCameraSel, [['', '(first camera)'], ...cameras.map((c) => [c.path, c.path])], current);
  }

  // Keeps the rig's sensor aperture matched to the chosen USD camera, as docs/INPUTS.md describes.
  // A focus distance that is the same on every sample becomes sensor.focusDistanceMm; an animated one is reported, not applied, since one rig holds one focus.
  function matchCameraToRig(cameraPath) {
    const camera = usdInventory?.cameras?.find((c) => c.path === (cameraPath || usdInventory.cameras[0]?.path));
    const cam = camera?.samples?.[0];
    if (!cam) return;
    const report = cameraLensReport(camera.samples, paraxialTrace(app.rig.lens, 587.56).efl, app.rig.camera.sceneUnitToMm);
    app.edit((d) => {
      // The camera renders a desqueezed image, so an anamorphic lens's sensor is narrower by its squeeze, and camera.fit says whether its focal length maps the lens to its field (rigCameraSensorWidth).
      d.sensor.width = rigCameraSensorWidth(app.rig, cam.horizontalApertureMm, cam.focalLengthMm || 0);
      d.sensor.height = cam.verticalApertureMm;
      if (report.focusMm && !report.focusMm.animated) d.sensor.focusDistanceMm = report.focusMm.min;
    }, 'sensor.width, sensor.height, sensor.focusDistanceMm (USD camera)');
    showLensNote(camera);
  }

  // Shows the lens match note of a scanned camera under the camera row, for the rig's lens and camera.fit (lensNote).
  function showLensNote(camera) {
    const efl = paraxialTrace(app.rig.lens, 587.56).efl;
    const unit = app.rig.camera.sceneUnitToMm;
    const first = camera.samples?.[0]?.focalLengthMm;
    const fitted = first > 0 ? cameraLensReport(camera.samples, first, unit) : null;
    const note = lensNote(cameraLensReport(camera.samples, efl, unit), { efl, fit: app.rig.camera.fit, fitted, firstMm: first });
    usdLensNote.textContent = note.text;
    usdLensNote.classList.toggle('hidden', !note.text);
    usdLensNote.classList.toggle('warn', note.warn);
  }

  // Shows the note again for the camera chosen now, after a change to the rig such as the lens fit.
  function refreshLensNote() {
    const cameras = usdInventory?.cameras || [];
    const camera = cameras.find((c) => c.path === usdSettings().camera) || cameras[0];
    if (camera) showLensNote(camera);
  }

  function renderUsdFrameRow() {
    const range = usdInventory?.frameRange;
    usdFrameRow.classList.toggle('hidden', !range);
    if (!range) return;
    usdFrameField.el.min = range.start;
    usdFrameField.el.max = range.end;
    usdFrameRange.textContent = `${range.start} to ${range.end}`;
    const frame = usdSettings().frame;
    usdFrameField.set(typeof frame === 'number' ? frame : range.start);
  }

  // Rebuilds the light list rows from the scanned inventory and the rig's current selection (sources.usd.lights).
  function renderUsdLights() {
    usdLightsBox.textContent = '';
    const lights = usdInventory?.lights || [];
    const types = [...new Set(lights.map((l) => l.type))].sort();
    setOptions(usdTypeSel, [['', 'all types'], ...types.map((t) => [t, t])], usdTypeFilter);
    const selection = usdSettings().lights;
    for (const light of lights) {
      if (usdTypeFilter && light.type !== usdTypeFilter) continue;
      const choice = selection[light.path] || {};
      const enabled = choice.enabled !== false;
      const checkbox = h('input', {
        type: 'checkbox', checked: enabled, doc: 'sources.usd.lights[].enabled',
        onchange: (e) => { setUsdLightEnabled(light.path, e.target.checked); },
      });
      const gainField = scrub({
        value: typeof choice.gain === 'number' ? choice.gain : 1.0, log: true, digits: 3, min: 0, max: 1000,
        doc: 'sources.usd.lights[].gain',
        onChange: (v) => setUsdLightGain(light.path, v),
      });
      const sample = light.samples?.[0] || {};
      const dim = sample.visibility === 'invisible' || light.type === 'DomeLight';
      usdLightsBox.append(h('div', null,
        h('div', { class: 'row', style: { gap: '6px' } },
          checkbox,
          h('span', { class: dim ? 'dim' : '', style: { flex: '1 1 auto', overflow: 'hidden', textOverflow: 'ellipsis' } }, `${light.path} (${light.type})`),
          gainField.el,
          iconButton('solo', '', () => soloUsdLight(light.path), { doc: 'src.input.lightSolo' })),
        usdSourceDetails(light.path, { geometry: !!sample.isGeometryLight, subsets: sample.subsets || [] })));
    }
  }

  // Rebuilds the mesh and xform rows from the scanned inventory (usdInventory.sources) and the rig's selection; a row is off unless its entry has enabled true.
  function renderUsdSources() {
    usdSourcesBox.textContent = '';
    const selection = usdSettings().lights;
    for (const source of usdInventory?.sources || []) {
      const choice = selection[source.path] || {};
      if (usdSourceFilter && choice.enabled !== true && !source.path.toLowerCase().includes(usdSourceFilter)) continue;
      const checkbox = h('input', {
        type: 'checkbox', checked: choice.enabled === true, doc: 'src.input.meshEnabled',
        onchange: (e) => { setUsdLightEnabled(source.path, e.target.checked); renderUsdSources(); },
      });
      const gainField = scrub({
        value: typeof choice.gain === 'number' ? choice.gain : 1.0, log: true, digits: 3, min: 0, max: 1000,
        doc: 'sources.usd.lights[].gain', onChange: (v) => setUsdLightGain(source.path, v),
      });
      usdSourcesBox.append(h('div', null,
        h('div', { class: 'row', style: { gap: '6px' } },
          checkbox,
          h('span', { class: choice.enabled === true ? '' : 'dim', style: { flex: '1 1 auto', overflow: 'hidden', textOverflow: 'ellipsis' } }, `${source.path} (${source.type})`),
          gainField.el),
        choice.enabled === true ? usdSourceDetails(source.path, { geometry: true, subsets: source.subsets || [] }) : null));
    }
  }

  // The settings of one source beyond its switch and gain (sources.usd.lights[path]).
  // Color, intensity, and exposure replace the light's own and apply to every light; a mesh or xform has white, 1, and 0 until they are set.
  // Type, faces, and radius say how a mesh light or a mesh or xform is placed: at the center of the box of its points or of one GeomSubset's faces (bounds), or at its origin (point), and the size of the emitter in scene units.
  // `set` writes a patch of the entry and `rerender` rebuilds the list the row belongs to; the host block passes its own.
  function usdSourceDetails(path, { geometry = false, subsets = [], set = setUsdLightField, rerender = renderUsdSources } = {}) {
    const choice = (app.rig ? usdSettings().lights[path] : null) || {};
    const hex =(c) => '#' + c.map((v) => Math.round(Math.min(1, Math.max(0, v)) * 255).toString(16).padStart(2, '0')).join('');
    const fromHex = (s) => [1, 3, 5].map((i) => parseInt(s.slice(i, i + 2), 16) / 255);
    const colorInput = h('input', {
      type: 'color', value: hex(Array.isArray(choice.color) ? choice.color : [1, 1, 1]),
      doc: 'sources.usd.lights[].color',
      // Each change while the picker is open applies at once; edits of one field coalesce into one undo step (app.edit).
      oninput: (e) => set(path, { color: fromHex(e.target.value) }),
    });
    const intensity = scrub({
      value: typeof choice.intensity === 'number' ? choice.intensity : 1.0, log: true, digits: 3, min: 0, max: 100000,
      doc: 'sources.usd.lights[].intensity', onChange: (v) => set(path, { intensity: v }),
    });
    const exposure = scrub({
      value: typeof choice.exposure === 'number' ? choice.exposure : 0.0, digits: 2, min: -20, max: 20,
      doc: 'sources.usd.lights[].exposure', onChange: (v) => set(path, { exposure: v }),
    });
    const cells = [
      h('span', { class: 'dim' }, 'color'), colorInput,
      h('span', { class: 'dim' }, 'intensity'), intensity.el,
      h('span', { class: 'dim' }, 'exposure'), exposure.el,
    ];
    const shape = choice.shape || 'auto';
    if (geometry) {
      const typeSel = select([['auto', 'auto'], ['bounds', 'bounds center'], ['point', 'origin']], shape, (v) => {
        set(path, { shape: v });
        rerender();
      }, { doc: 'sources.usd.lights[].shape' });
      const radius = scrub({
        value: typeof choice.radius === 'number' ? choice.radius : 0.0, digits: 3, min: 0, max: 1e6,
        doc: 'sources.usd.lights[].radius',
        onChange: (v) => set(path, { radius: v > 0 ? v : undefined }),
      });
      cells.push(h('span', { class: 'dim' }, 'type'), typeSel);
      if (subsets.length && shape !== 'point') {
        const facesSel = select([['', 'whole mesh'], ...subsets.map((n) => [n, n])], typeof choice.subset === 'string' ? choice.subset : '', (v) => set(path, { subset: v || undefined }), { doc: 'sources.usd.lights[].subset' });
        cells.push(h('span', { class: 'dim' }, 'faces'), facesSel);
      }
      cells.push(h('span', { class: 'dim' }, 'radius'), radius.el);
    }
    return h('div', { class: 'row', style: { gap: '6px', flexWrap: 'wrap', paddingLeft: '22px' } }, ...cells);
  }

  // Sets fields of one source's entry; a field set to undefined is removed, so the light's own value or the default applies again.
  function setUsdLightField(path, patch) {
    app.edit((d) => {
      const entry = { ...d.sources.usd.lights[path], ...patch };
      for (const key of Object.keys(entry)) if (entry[key] === undefined) delete entry[key];
      d.sources.usd.lights[path] = entry;
    }, `sources.usd.lights.${path}.${Object.keys(patch)[0]}`);
    extractUsd();
  }

  function setUsdLightEnabled(path, enabled) {
    app.edit((d) => {
      const lights = d.sources.usd.lights;
      lights[path] = { ...lights[path], enabled };
    }, `sources.usd.lights.${path}.enabled`);
    extractUsd();
  }

  function setUsdLightGain(path, gain) {
    app.edit((d) => {
      const lights = d.sources.usd.lights;
      lights[path] = { ...lights[path], gain };
    }, `sources.usd.lights.${path}.gain`);
    extractUsd();
  }

  function soloUsdLight(path) {
    app.edit((d) => {
      for (const light of usdInventory?.lights || []) {
        d.sources.usd.lights[light.path] = { ...d.sources.usd.lights[light.path], enabled: light.path === path };
      }
    }, 'sources.usd.lights (solo)');
    renderUsdLights();
    extractUsd();
  }

  function selectAllUsdLights(enabled) {
    app.edit((d) => {
      for (const light of usdInventory?.lights || []) {
        d.sources.usd.lights[light.path] = { ...d.sources.usd.lights[light.path], enabled };
      }
    }, 'sources.usd.lights (all or none)');
    renderUsdLights();
    extractUsd();
  }

  // Opens the stage in the USD row, or reads it again after a change to its settings.
  // Over a loaded plate or plate sequence the stage opens beside it and the plate stays: a plate sequence reads the stage at the time code of each frame's number (sourcesSequence.js stageAt), a single plate at sources.usd.frame.
  // With no plate, a stage with an authored time code range opens as a sequence of its integer time codes, and any other stage is read once.
  async function extractUsd() {
    const path = cleanPath(usdPath.value);
    if (!path) return;
    if (!requireSidecar('USD')) return;
    const opened = readsStage() && (!usdInventory || usdInventory.path !== path) ? await openStage(path) : undefined;
    if (opened === null) return;
    prefs.set('sources.usdPath', path);
    app.edit((d) => { d.sources.usd.path = path; }, 'sources.usd.path');
    if (!readsStage()) {
      note(`Sources is ${SOURCE_MODE_LABELS[app.rig.sources.mode]}. Set Sources to 3D or Plate + 3D in the Input section to read a stage.`);
      return;
    }
    const { frame } = usdSettings();
    const overPlate = pane.hasPlate();
    if (overPlate) {
      pane.stage = { path };
      labelInputs(...plateLabel());
      syncRows();
      // A plate sequence reads the stage per frame; the changed stage signature makes it read again (refreshSequence).
      if (app.sequence) {
        pane.scheduleExtract(0);
        app.status(`${baseName(path)} over ${app.sequence.name}: the stage is read at each frame's number`);
      } else await readStage(path, opened);
      return;
    }
    // A stage with an authored time code range opens as a sequence of its integer time codes, for the transport and the playback caches.
    const range = usdInventory?.path === path ? usdInventory.frameRange : null;
    if (range && app.sequence?.kind === 'usd' && app.sequence.path === path) {
      // The open sequence rereads its frames when a light or camera setting changes the signature (refreshSequence).
      pane.scheduleExtract(0);
      return;
    }
    if (range && Math.floor(range.end) > Math.ceil(range.start)) {
      const frames = [];
      for (let t = Math.ceil(range.start); t <= Math.floor(range.end); t++) frames.push(t);
      pane.stage = { path };
      setPlate(null);
      pane.testOn.checked = false;
      pane.test.on = false;
      app.updateScene((s) => { s.emitters.manual[0] = { ...pane.test }; });
      const at = typeof frame === 'number' ? frame : frames[0];
      pane.startSequence({ kind: 'usd', name: baseName(path), path, frames, fps: range.timeCodesPerSecond || null }, at);
      pane.trackRow.classList.add('hidden');
      app.status(`${baseName(path)}: ${frames.length} frames, ${frames[0]} to ${frames.at(-1)}${range.timeCodesPerSecond ? ` at ${range.timeCodesPerSecond} fps` : ''}`);
      return;
    }
    if (!(await readStage(path, opened))) return;
    setPlate(null);
    pane.testOn.checked = false;
    pane.test.on = false;
    app.updateScene((s) => { s.emitters.manual[0] = { ...pane.test }; });
  }

  // Reads the lights of the stage at path at sources.usd.frame (or the response `opened` already holds) and makes it the open stage with those lights.
  // Returns false when the stage could not be read.
  async function readStage(path, opened = undefined) {
    const { camera, lights, includeDome, frame } = usdSettings();
    try {
      app.status(`Reading ${path}`);
      const res = opened || await sidecar.usdEmitters(path, app.rig, camera, { lights, includeDome, time: typeof frame === 'number' ? frame : undefined });
      pane.stage = { path };
      pane.setStageEmitters(res.emitters || []);
      app.status(usdSummary(res));
      return true;
    } catch (err) {
      app.status(err.message, true);
      return false;
    }
  }

  function syncRows() {
    const on = sidecar.available;
    sourceRow.classList.toggle('hidden', !on);
    cameraRow.classList.toggle('hidden', !(on && exr.info && app.rig.sources.mode === 'position'));
    const presets = sidecar.channelPresets.length ? sidecar.channelPresets : ['generic'];
    if (presetSel.options.length !== presets.length) {
      const saved = prefs.get('sources.preset', 'generic');
      setOptions(presetSel, presets, presets.includes(saved) ? saved : presets[0]);
    }
    const usdOn = on && readsStage();
    usdRow.classList.toggle('hidden', !usdOn);
    usdCameraRow.classList.toggle('hidden', !usdOn);
    usdOcclusionRow.classList.toggle('hidden', !usdOn);
    usdLightsRow.classList.toggle('hidden', !usdOn);
    usdLightsListRow.classList.toggle('hidden', !usdOn);
    const hasSources = usdOn && (usdInventory?.sources?.length ?? 0) > 0;
    usdSourcesRow.classList.toggle('hidden', !hasSources);
    usdSourcesListRow.classList.toggle('hidden', !hasSources);
    usdFrameRow.classList.toggle('hidden', !usdOn || !usdInventory?.frameRange || (!!app.sequence && app.sequence.kind !== 'usd'));
    videoOptsRow.classList.toggle('hidden', !(on && exr.info?.video));
  }

  Object.assign(pane, { syncOcclusion, refreshLensNote, presetSel, chanRow, cameraText, FIT_OPTIONS, usdFitSel, usdFrameField, videoOptsRow, modeSel, plateSqueezeSel, inputGroup, exr });
}
