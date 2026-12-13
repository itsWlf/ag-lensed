// Host block of the sources pane (panes/sourcesPane.js): the read only block a host window shows in place of the Input section, its light rows, and the request for the emitters of the host scene.

import { h, fmt, select } from '../ui/dom.js';
import { scrub } from '../ui/scrub.js';
import { group, props } from '../ui/layout.js';
import { sidecar } from '../io/sidecar.js';
import { hostBlock, hostLightRows, hostUsdBody, hostUsdKey, usdSummary, skippedReasons, hostTitle, hostReadsScene } from './hostSources.js';

// Adds the host block to pane, the object the modules of the sources pane share.
export function installHostBlock(pane, app) {
  Object.assign(pane, { setHost, syncHost, requestHostUsd });

  // Host block: in a host window it takes the place of the Input section and shows the node's Sources choice read only (setHost below).
  // For a 3D scene it lists the scene's lights with an on switch and a gain each (sources.usd.lights) and the dome switch (sources.usd.includeDome).
  const hostGroup = group('src.host', 'From the host');
  hostGroup.el.classList.add('hidden');
  const hostTitleEl = hostGroup.el.querySelector('.ghead > span:not(.count)');
  const hostSourceText = h('span', { class: 'readout' });
  const hostDetailLabel = h('label', null, 'input');
  const hostDetailText = h('span', { class: 'readout', style: { whiteSpace: 'normal' } });
  const hostCameraText = h('span', { class: 'readout', style: { overflow: 'hidden', textOverflow: 'ellipsis' } });
  const hostDome = h('input', {
    type: 'checkbox', doc: 'sources.usd.includeDome',
    onchange: (e) => app.edit((d) => { d.sources.usd.includeDome = e.target.checked; }, 'sources.usd.includeDome'),
  });
  const hostFitSel = select(pane.FIT_OPTIONS, app.doc.camera?.fit || 'camera', pane.applyLensFit, { doc: 'src.host.lensFit' });
  const hostFitLabel = h('label', { doc: 'src.host.lensFit' }, 'lens fit');
  const hostCameraLabel = h('label', { doc: 'src.host.camera' }, 'camera');
  const hostDomeLabel = h('label', { doc: 'sources.usd.includeDome' }, 'dome');
  const hostInfo = props([
    h('label', { doc: 'src.host.sources' }, 'sources'), hostSourceText,
    hostDetailLabel, hostDetailText,
    hostCameraLabel, hostCameraText,
    hostFitLabel, hostFitSel,
    hostDomeLabel, hostDome,
  ]);
  const hostLightsBox = h('div', { class: 'usd-lights', style: { flex: '1 1 auto', minWidth: '0' } });
  const hostLightsRow = h('div', { class: 'row', style: { maxHeight: '200px', overflowY: 'auto', alignItems: 'flex-start' } }, hostLightsBox);
  const hostSummary = h('div', { class: 'row dim', style: { whiteSpace: 'normal' } });
  const hostLightRowsBox = h('div', { class: 'sources-rows' }, hostLightsRow, hostSummary);
  hostGroup.body.append(hostInfo, hostLightRowsBox);
  // The host window's link ({kind, host, node, sceneLights}) and its Sources choice, null in the standalone app.
  pane.host = null;
  pane.hostKind = null;
  // Emitters of the host's 3D scene, the rig fields they were asked for with (hostUsdKey), and a counter that drops stale answers.
  pane.hostList = [];
  pane.hostKey = '';
  let hostSeq = 0;
  // The light rows of the host block, by light path: {checkbox, gainField, reason, name}.
  const hostRows = new Map();

  // Host window.

  // Switches the pane to a host window's block, or back to the standalone Input section with null.
  // info is {kind, host, node, sceneLights}: kind is the node's Sources choice (hostSources.js hostSourceKind), sceneLights the link's scene lights for "3d" and "plate3d".
  // The 3D scene's emitters are asked for when the rig arrives or a field they read changes (the rig listener below).
  function setHost(info) {
    pane.host = info?.kind ? info : null;
    pane.hostKind = pane.host?.kind || null;
    const block = hostBlock(pane.hostKind);
    pane.inputGroup.el.classList.toggle('hidden', !block.input);
    hostGroup.el.classList.toggle('hidden', !block.host);
    pane.detectGroup.el.classList.toggle('hidden', !block.detection);
    pane.testGroup.el.classList.toggle('hidden', !block.manual);
    pane.openBtn.classList.toggle('hidden', !block.input);
    pane.clearBtn.classList.toggle('hidden', !block.input);
    pane.hostList = [];
    pane.hostKey = '';
    hostSeq++;
    hostRows.clear();
    hostLightsBox.textContent = '';
    hostSummary.textContent = '';
    if (pane.host) {
      hostTitleEl.textContent = hostTitle(pane.host.host, pane.host.node);
      hostSourceText.textContent = { plate: 'Plate', '3d': '3D scene', manual: 'Manual', plate3d: 'Plate + 3D scene' }[pane.hostKind];
      for (const el of [hostCameraLabel, hostCameraText, hostFitLabel, hostFitSel, hostDomeLabel, hostDome, hostLightRowsBox]) el.classList.toggle('hidden', !block.lights);
      if (block.lights) {
        hostCameraText.textContent = pane.host.sceneLights?.camera?.path || 'none';
        hostCameraText.title = hostCameraText.textContent;
        renderHostLights();
        if (!pane.host.sceneLights) hostSummary.textContent = `The link carries no scene lights from ${pane.host.node || 'the node'}.`;
      }
      syncHost();
    }
    pane.emitTest();
  }

  // The host block's input line and the controls that follow the rig.
  function syncHost() {
    if (!pane.host) return;
    if (pane.hostKind === 'plate') {
      hostDetailLabel.textContent = 'plate';
      const squeeze = app.rig?.sources?.plateSqueeze === 'squeezed' ? 'squeezed anamorphic' : 'spherical or desqueezed';
      hostDetailText.textContent = app.plate ? `the node's input, ${app.plate.width} x ${app.plate.height}, ${squeeze}` : "the node's input, not read";
    } else if (hostReadsScene(pane.hostKind)) {
      const lights = pane.host.sceneLights?.lights?.length ?? 0;
      const time = pane.host.sceneLights?.timeCode;
      hostDetailLabel.textContent = 'scene';
      const plate = pane.hostKind === 'plate3d' ? `the node's input${app.plate ? `, ${app.plate.width} x ${app.plate.height},` : ''} and ` : '';
      hostDetailText.textContent = `${plate}the 3D scene plugged into the node, ${lights} light${lights === 1 ? '' : 's'}${typeof time === 'number' ? ` at time ${fmt(time, 2)}` : ''}`;
    } else {
      hostDetailLabel.textContent = 'source';
      hostDetailText.textContent = 'the manual source below, no plate sources';
    }
    if (hostReadsScene(pane.hostKind) && app.rig) {
      hostDome.checked = !!app.rig.sources.usd?.includeDome;
      hostFitSel.value = app.rig.camera.fit;
      for (const row of hostLightRows(pane.host.sceneLights, pane.usdSettings().lights)) {
        const r = hostRows.get(row.path);
        if (!r) continue;
        r.checkbox.checked = row.enabled;
        r.gainField.set(row.gain);
      }
    }
  }

  // One row per light of the host's scene lights: on switch, path and type, why it gave no emitter, and gain.
  function renderHostLights() {
    hostLightsBox.textContent = '';
    hostRows.clear();
    for (const row of hostLightRows(pane.host.sceneLights, app.rig ? pane.usdSettings().lights : {})) {
      const checkbox = h('input', {
        type: 'checkbox', checked: row.enabled, doc: 'sources.usd.lights[].enabled',
        onchange: (e) => setHostLight(row.path, { enabled: e.target.checked }),
      });
      const gainField = scrub({
        value: row.gain, log: true, digits: 3, min: 0, max: 1000, doc: 'sources.usd.lights[].gain',
        onChange: (v) => setHostLight(row.path, { gain: v }),
      });
      const name = h('span', { title: row.path, style: { flex: '1 1 auto', minWidth: '0', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' } }, `${row.path} (${row.type})`);
      const reason = h('span', { class: 'dim', style: { flex: '0 1 auto', minWidth: '0', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' } });
      gainField.el.style.flex = 'none';
      hostLightsBox.append(h('div', null,
        h('div', { class: 'row nowrap', style: { gap: '6px' } }, checkbox, name, reason, gainField.el),
        pane.usdSourceDetails(row.path, { geometry: row.geometry, subsets: row.subsets, set: setHostLightField, rerender: renderHostLights })));
      hostRows.set(row.path, { checkbox, gainField, reason, name });
    }
  }

  // Sets fields of one host light's entry; a field set to undefined is removed.
  // The mapping reads the placement candidates the host recorded, so no scene read is needed.
  function setHostLightField(path, patch) {
    app.edit((d) => {
      const entry = { ...d.sources.usd.lights[path], ...patch };
      for (const key of Object.keys(entry)) if (entry[key] === undefined) delete entry[key];
      d.sources.usd.lights[path] = entry;
    }, `sources.usd.lights.${path}.${Object.keys(patch)[0]}`);
  }

  function setHostLight(path, patch) {
    app.edit((d) => {
      const lights = d.sources.usd.lights;
      lights[path] = { ...lights[path], ...patch };
    }, `sources.usd.lights.${path}.${Object.keys(patch)[0]}`);
  }

  // Asks the sidecar for the emitters of the host's scene lights with the current rig (POST /api/usd/emitters with scene); the stage is not read.
  async function requestHostUsd() {
    pane.hostKey = hostUsdKey(app.rig);
    const seq = ++hostSeq;
    if (!pane.host?.sceneLights) {
      pane.hostList = [];
      pane.emitTest();
      return;
    }
    if (!pane.requireSidecar('The 3D scene')) return;
    try {
      const res = await sidecar.usdSceneEmitters(hostUsdBody(pane.host.sceneLights, app.rig));
      if (seq !== hostSeq) return;
      pane.hostList = res.emitters || [];
      const reasons = skippedReasons(res);
      for (const [path, r] of hostRows) {
        r.reason.textContent = reasons[path] ? `skipped: ${reasons[path]}` : '';
        r.reason.title = r.reason.textContent;
        r.name.classList.toggle('dim', !!reasons[path]);
      }
      const text = usdSummary(res);
      hostSummary.textContent = text;
      app.status(text, false, 'extract');
      pane.emitTest();
    } catch (err) {
      if (seq !== hostSeq) return;
      pane.hostKey = '';
      hostSummary.textContent = err.message;
      app.status(err.message, true, 'extract');
    }
  }

  Object.assign(pane, { hostGroup });
}
