// The renderer API of the browser host, kept as a thin wrapper over the engine (docs/ENGINE.md).
// The viewport, the export jobs, the ghost fit tools, and the test pages call it; every call maps onto the engine without changing what is drawn.
// setRig, setEmitters, setPlate, and setFrame set one field of the engine's scene; render(options) is engine.render with options as the view; setViewGains patches the view gains.
// The engine is the Rust engine compiled to WebAssembly (host/web/gpu/wasmEngine.js).

import { createEngine, engineDevice } from './wasmEngine.js';
import { WebGPUUnavailableError } from './device.js';

// Resolves to the GPUDevice createRenderer takes, on which the page's other GPU work beside a renderer runs (the STMap generator, the playback cache, frame timing, the test pages).
// It is the engine's own device, shared by every renderer of the page.
// Rejects with a WebGPUUnavailableError that says what is missing.
export async function requestRendererDevice() {
  if (typeof navigator === 'undefined' || !navigator.gpu) {
    throw new WebGPUUnavailableError(
      'WebGPU is not available in this browser. Use a recent Chrome or Edge on a machine with a supported GPU, served from http://127.0.0.1 or https.');
  }
  try {
    return await engineDevice();
  } catch (err) {
    throw new WebGPUUnavailableError(`WebGPU device request failed: ${err && err.message ? err.message : err}`);
  }
}

// Creates the renderer for a device and an optional canvas context.
// Returns {setRig(rig), setEmitters(list), setPlate(image), setFrame(n), setViewGains(patch), setDraft(settings), layerSizes(settings), render(options), readback(opts), renderLayers(request), capture(slots, stages, frame), present(slots, frame), setCullHeadroom(stops), settled(), applied(), destroy(), ready, stats, onChange}.
// setPlate takes {width, height, data: Float32Array RGB linear} or null; onChange, when set, is called when asynchronous work finishes and the frame should be drawn again.
// render(options) accepts {isolate: ghostId} to draw only that ghost; with no options it draws what the rig enables.
// readback(opts) resolves to {width, height, data: Float32Array} of linear RGB (docs/ENGINE.md, Readback).
// `ready` resolves when the kernels are compiled; calls made earlier are kept and run then.
export function createRenderer(device, context) {
  const engine = createEngine(device, { context: context || null });
  return {
    setRig: (rig) => engine.setScene({ rig }),
    setEmitters: (list) => engine.setScene({ emitters: list }),
    setPlate: (image) => engine.setScene({ plate: image }),
    setFrame: (n) => engine.setScene({ frame: n }),
    setViewGains: (patch) => engine.setView({ layerGains: patch || {} }),
    setDisplay: (mode) => engine.setView({ display: mode }),
    setHostView: (view) => engine.setHostView(view),
    setDraft: (settings) => engine.setDraft(settings),
    // The layer sizes {layerSize, ghostLayerSize, patternLayerSize} the rig as set is drawn at with draft settings (null for full quality), or null before the engine module loads.
    layerSizes: (settings) => engine.layerSizes(settings),
    render: (options) => engine.render(options),
    readback: (opts) => engine.readback(opts),
    renderLayers: (request) => engine.renderLayers(request),
    capture: (slots, stages, frame) => engine.capture(slots, stages, frame),
    present: (slots, frame) => engine.present(slots, frame),
    setCullHeadroom: (stops) => engine.setCullHeadroom(stops),
    settled: () => engine.settled(),
    // Resolves when the engine draws from every scene change made so far, which it packs in a Worker.
    applied: () => engine.applied(),
    destroy: () => engine.dispose(),
    ready: engine.ready,
    // Resolves to the GPUDevice the engine draws with, which is its own when the device given is not.
    ownDevice: engine.ownDevice,
    get stats() {
      return engine.stats;
    },
    get onChange() {
      return engine.onChange;
    },
    set onChange(fn) {
      engine.onChange = fn;
    },
  };
}
