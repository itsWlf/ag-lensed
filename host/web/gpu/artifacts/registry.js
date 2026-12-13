// Artifact registry: the render stages in their declared order and the layers each produces.
// The engine draws the stages (engine/lensed-gpu/src/registry.rs holds the same lists); this file holds only data and pure helpers, so Node tests, the layer panel, the export jobs, and the playback cache read the same lists.
// docs/ENGINE.md describes the contract.
//
// Layer fields:
// name: the layer key of renderLayers, the layer panel, and the EXR layer name.
// resolution: "sensor" (the primary layer size, sensor.cols by sensor.rows), "ghost" (render.ghostScale times that), or "pattern" (render.patternScale times that, the pattern layer).
// preScale: "ghost" when the layer's values carry the ghost pre-scale of the rgba16float path (FP16_GHOST_PRESCALE in engine/lensed-gpu/src/gpu.rs), which an export divides out; absent for unscaled layers.
// role: "sum" (adds to the beauty frame), "gain" (multiplies it), "reference" (not part of the sum), "difference" (the sensor response layers), or "ghost" (one per ghost).
// request: the renderLayers request flag that asks for the layer.
// available(rig, env): whether an export can carry the layer; env is {plateLoaded}.
// snapshot: true when renderLayers copies the layer from the renderer's own layers or draws it into an export texture; otherwise the stage hands out its own texture (exportLayer).
// cache: the playback cache stage the layer is, "traced" (drawn by the ghost trace), "plate", or "post" (drawn with its section enabled at gain 1 and scaled when composited); absent for layers that are not cached.
// row: the layer panel row {label, kind, gainPath, panel}, or absent; the row's switches are those of its key in core/switches.js ROW_SWITCHES, and core/switches.js rowOn tells whether a rig has it on.
// A stage may declare rows of its own: [{key, label, kind: 'switch', panel}], rows with a switch and no gain (lens blur and the depth of field change the plate, and the sensor response row switches the low pass filter, the mosaic, and the highlights).
// panel is the rig panel group key (host/web/ui/layout.js group(), as used in host/web/panes/rigPanel.js) that the quick panel (host/web/panes/quickbar.js) opens when a row's title is double clicked, or "sources" for the plate row, which has no rig group and focuses the sources pane instead.
// exportLabel: the label of the request flag in the render dialog, and exportHint the reason it is unavailable.

import { responseActive } from '../../../../core/response.js';
import { edgeScatterActive } from '../../../../core/edgescatter.js';
import { contaminationActive } from '../../../../core/contamination.js';
import { ROW_SWITCHES } from '../../../../core/switches.js';

const on = (section) => !!(section && section.enabled);

// Whether a normalized rig draws walls: the walls lens.barrel derives or a list of the rig's own (lens.walls).
function hasWalls(rig) {
  return !!rig.lens && Array.isArray(rig.lens.walls) && rig.lens.walls.length > 0;
}

// The stages, in the order the renderer encodes them; this list is the only place the order is written.
export const STAGE_ORDER = ['plate', 'lensBlur', 'primary', 'ghosts', 'starburst', 'glare', 'dust', 'edgeScatter', 'sensorDust', 'sensorStage', 'response'];

// Order of the layer roles in a layered EXR, after the beauty frame.
export const ROLE_ORDER = ['sum', 'gain', 'reference', 'difference', 'ghost'];

// Key of the beauty frame in renderLayers.
export const BEAUTY = 'beauty';

// Declarations by stage id: {id, rigSection, layers, enabled(rig)}.
export const DECLARATIONS = {
  plate: {
    id: 'plate',
    rigSection: 'render',
    layers: [{
      name: 'plate', resolution: 'sensor', role: 'reference', request: 'plate', snapshot: true, cache: 'plate',
      available: (rig, env) => !!env.plateLoaded,
      row: { label: 'plate', kind: 'plate', panel: 'sources' },
      exportLabel: 'Plate', exportHint: 'No plate is loaded',
    }],
    enabled: (rig) => !!rig.render,
  },
  lensBlur: {
    id: 'lensBlur',
    rigSection: 'lensBlur',
    layers: [],
    rows: [
      { key: 'lensBlur', label: 'lens blur', kind: 'switch', panel: 'lensBlur' },
      { key: 'depthOfField', label: 'depth of field', kind: 'switch', panel: 'depthOfField' },
    ],
    enabled: (rig) => on(rig.lensBlur),
  },
  primary: {
    id: 'primary',
    rigSection: 'render',
    layers: [{
      name: 'primary', resolution: 'sensor', role: 'sum', request: 'primary', snapshot: true, cache: 'traced',
      available: () => true,
      row: { label: 'primary', kind: 'primary', panel: 'render' },
      exportLabel: 'Primary', exportHint: 'render.primary is off in the rig', exportEnabled: (rig) => !!rig.render.primary,
    }],
    enabled: (rig) => !!(rig.render.primary || on(rig.sensor && rig.sensor.bloom)),
  },
  // The ghost trace draws the reflection ghosts into the ghosts layer while render.ghosts is on, and the wall paths (core/ghosts.js isWallGhostId) into the barrel layer at lens.barrel.gain whenever the lens has walls.
  // In a frame both are drawn into the renderer's one ghost layer; an export draws the wall paths into the barrel texture, which the ghost layer takes after its snapshot.
  // The playback cache keeps both in its ghosts layer, so the barrel layer has no cache stage of its own.
  ghosts: {
    id: 'ghosts',
    rigSection: 'ghosts',
    layers: [
      {
        name: 'ghosts', resolution: 'ghost', preScale: 'ghost', role: 'sum', request: 'ghosts', snapshot: true, cache: 'traced',
        available: () => true,
        row: { label: 'ghosts', kind: 'group', panel: 'ghosts' },
        exportLabel: 'Ghosts (combined)', exportHint: 'render.ghosts is off in the rig', exportEnabled: (rig) => !!rig.render.ghosts,
      },
      {
        name: 'barrel', resolution: 'ghost', preScale: 'ghost', role: 'sum', request: 'barrel', snapshot: true, dropWhenBlack: true,
        available: (rig) => hasWalls(rig),
        row: { label: 'barrel', kind: 'artifact', gainPath: 'lens.barrel.gain', panel: 'barrel' },
        exportLabel: 'Barrel', exportHint: 'The lens has no walls (lens.barrel or lens.walls)',
      },
      { name: 'ghost', resolution: 'ghost', preScale: 'ghost', role: 'ghost', request: 'perGhost', snapshot: true, available: () => true },
    ],
    enabled: (rig) => !!rig.render.ghosts || hasWalls(rig),
  },
  starburst: {
    id: 'starburst',
    rigSection: 'starburst',
    layers: [{
      name: 'starburst', resolution: 'pattern', preScale: 'ghost', role: 'sum', request: 'starburst', snapshot: true, cache: 'post', dropWhenBlack: true,
      available: (rig) => on(rig.starburst),
      row: { label: 'starburst', kind: 'artifact', gainPath: 'starburst.gain', panel: 'starburst' },
      exportLabel: 'Starburst', exportHint: 'starburst.enabled is off in the rig',
    }],
    enabled: (rig) => on(rig.starburst),
  },
  glare: {
    id: 'glare',
    rigSection: 'glare',
    layers: [{
      name: 'glare', resolution: 'pattern', preScale: 'ghost', role: 'sum', request: 'glare', snapshot: true, cache: 'post', dropWhenBlack: true,
      available: (rig) => on(rig.glare),
      row: { label: 'glare', kind: 'artifact', gainPath: 'glare.gain', panel: 'glare' },
      exportLabel: 'Glare', exportHint: 'glare.enabled is off in the rig',
    }],
    enabled: (rig) => on(rig.glare),
  },
  // Lens contamination screens the iris mask (encodeIris) and draws its scatter (dust halos, scratch streaks, smudge and haze) into a layer of its own at contamination.gain, whatever the starburst and the glare do.
  // Its row switches contamination.enabled, the master over the components.
  dust: {
    id: 'dust',
    rigSection: 'contamination',
    layers: [{
      name: 'contamination', resolution: 'pattern', preScale: 'ghost', role: 'sum', request: 'contamination', snapshot: true, cache: 'post', dropWhenBlack: true,
      available: (rig) => !!rig.contamination && contaminationActive(rig),
      row: { label: 'contamination', kind: 'artifact', gainPath: 'contamination.gain', panel: 'contamination' },
      exportLabel: 'Contamination', exportHint: 'Every lens contamination component is off in the rig',
    }],
    contributesTo: ['contamination'],
    enabled: (rig) => !!rig.contamination,
  },
  // Edge scatter (lens.edgeFinish, core/edgescatter.js) draws the diffuse scatter of the rims and walls into a layer of its own at edgeScatter.gain.
  edgeScatter: {
    id: 'edgeScatter',
    rigSection: 'edgeScatter',
    layers: [{
      name: 'edgeScatter', resolution: 'pattern', preScale: 'ghost', role: 'sum', request: 'edgeScatter', snapshot: true, cache: 'post', dropWhenBlack: true,
      available: (rig) => !!rig.lens && edgeScatterActive(rig),
      row: { label: 'edge scatter', kind: 'artifact', gainPath: 'edgeScatter.gain', panel: 'edgeScatter' },
      exportLabel: 'Edge scatter', exportHint: 'No rim or wall has a finish (lens.edgeFinish), or edgeScatter.enabled is off in the rig',
    }],
    contributesTo: ['edgeScatter'],
    enabled: (rig) => !!rig.lens && edgeScatterActive(rig),
  },
  sensorStage: {
    id: 'sensorStage',
    rigSection: 'sensor',
    layers: [
      {
        name: 'bloom', resolution: 'sensor', role: 'sum', request: 'bloom', dropWhenBlack: true,
        available: (rig) => on(rig.sensor.bloom),
        row: { label: 'bloom', kind: 'artifact', gainPath: 'sensor.bloom.gain', panel: 'sensorArtifacts' },
        exportLabel: 'Bloom', exportHint: 'sensor.bloom.enabled is off in the rig',
      },
      {
        name: 'halation', resolution: 'sensor', role: 'sum', request: 'halation', dropWhenBlack: true,
        available: (rig) => on(rig.sensor.halation),
        row: { label: 'halation', kind: 'artifact', gainPath: 'sensor.halation.gain', panel: 'sensorArtifacts' },
        exportLabel: 'Halation', exportHint: 'sensor.halation.enabled is off in the rig',
      },
    ],
    enabled: (rig) => on(rig.sensor.bloom) || on(rig.sensor.halation),
  },
  sensorDust: {
    id: 'sensorDust',
    rigSection: 'sensor.dust',
    layers: [{
      name: 'dust', resolution: 'sensor', role: 'gain', request: 'dust',
      available: (rig) => on(rig.sensor.dust),
      row: { label: 'sensor dust', kind: 'gain', gainPath: 'sensor.dust.gain', panel: 'sensorArtifacts' },
      exportLabel: 'Sensor dust (gain)', exportHint: 'sensor.dust.enabled is off in the rig',
    }],
    enabled: (rig) => on(rig.sensor.dust),
  },
  // The sensor response replaces the beauty frame with its image and adds three difference layers, all asked for with the request flag "response".
  response: {
    id: 'response',
    rigSection: 'sensor',
    layers: [
      {
        name: 'response', resolution: 'sensor', role: 'difference', request: 'response', dropWhenBlack: true,
        available: () => true,
        exportLabel: 'Sensor response (response, noise, grain)', exportHint: 'Every sensor response section (olpf, mosaic, noise, grain, highlights) is off in the rig',
        exportEnabled: (rig) => !!rig.sensor && responseActive(rig),
      },
      {
        name: 'noise', resolution: 'sensor', role: 'difference', request: 'response', dropWhenBlack: true,
        available: () => true,
        row: { label: 'noise', kind: 'artifact', gainPath: 'sensor.noise.gain', panel: 'sensorResponse' },
      },
      {
        name: 'grain', resolution: 'sensor', role: 'difference', request: 'response', dropWhenBlack: true,
        available: () => true,
        row: { label: 'grain', kind: 'artifact', gainPath: 'sensor.grain.gain', panel: 'sensorResponse' },
      },
    ],
    rows: [{ key: 'sensorResponse', label: 'sensor response', kind: 'switch', panel: 'sensorResponse' }],
    enabled: (rig) => !!rig.sensor && responseActive(rig),
  },
};

// The declarations in stage order.
export function declarations() {
  return STAGE_ORDER.map((id) => DECLARATIONS[id]);
}

// Every layer in stage order, each with the id of the stage that produces it as `stage`.
function allLayers() {
  return declarations().flatMap((d) => d.layers.map((l) => ({ ...l, stage: d.id })));
}

// The layers in layered EXR order: by ROLE_ORDER, then by stage order.
function exrLayers() {
  const list = allLayers();
  return ROLE_ORDER.flatMap((role) => list.filter((l) => l.role === role));
}

// Layer keys in layered EXR order with the beauty frame first, for sorting renderLayers output.
export function exrOrder() {
  return [BEAUTY, ...exrLayers().map((l) => l.name)];
}

// Names of the layers with role "sum": the layers that add up to the beauty frame, in EXR order.
export function sumLayerNames() {
  return exrLayers().filter((l) => l.role === 'sum').map((l) => l.name);
}

// Layer names an export drops when they come out black.
export function dropWhenBlack() {
  return new Set(allLayers().filter((l) => l.dropWhenBlack).map((l) => l.name).concat(['ghost']));
}

// Layer panel rows in stage order: {key, role, label, kind, gainPath, panel, switches}, switches the row's rig switches (core/switches.js ROW_SWITCHES), empty for the plate.
export function panelRows() {
  return declarations().flatMap((d) => [
    ...d.layers.filter((l) => l.row).map((l) => ({ key: l.name, role: l.role, ...l.row })),
    ...(d.rows || []).map((r) => ({ role: 'switch', ...r })),
  ]).map((r) => ({ ...r, switches: ROW_SWITCHES[r.key] || [] }));
}

// renderLayers request flags other than perGhost, in stage order, each {key, label, hint, enabled(rig)} with the first layer that carries it.
export function exportRequests() {
  const seen = new Map();
  for (const l of allLayers()) {
    if (l.request === 'perGhost' || seen.has(l.request)) continue;
    seen.set(l.request, {
      key: l.request,
      label: l.exportLabel,
      hint: l.exportHint,
      enabled: l.exportEnabled || ((rig) => l.available(rig, { plateLoaded: true })),
      layers: allLayers().filter((m) => m.request === l.request).length,
    });
  }
  return [...seen.values()];
}

// Names of the playback cache stages in stage order; kind narrows them to "traced", "plate", or "post".
export function cachedStages(kind = null) {
  return allLayers().filter((l) => l.cache && (!kind || l.cache === kind)).map((l) => l.name);
}

// Names of the cached stages that read the plate: the traced layers and the plate layer.
export function plateStages() {
  return allLayers().filter((l) => l.cache === 'traced' || l.cache === 'plate').map((l) => l.name);
}
