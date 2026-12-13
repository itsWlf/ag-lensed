// Tuned constants of the WebGPU host, collected in one place.
// Settings of the image live in the rig; these are sizes and limits of the implementation.
// Pure module: no GPU access, so Node tests and workers can import it.

// ---- Engine wrapper and its Workers (host/web/gpu/wasmEngine.js, wasmPackWorker.js) ----

// Largest number of probe Workers; the pool uses navigator.hardwareConcurrency minus 2, at least 1 and at most this.
export const PROBE_WORKERS_MAX = 6;

// Lens registrations kept in the probe Workers; older ones are dropped.
export const MAX_WORKER_LENSES = 8;

// Largest number of Workers that build field dependent starburst patterns at once.
export const STARBURST_FIELD_WORKERS_MAX = 4;

// Emitters, first in the emitter list, whose rim loss ledger renderer.stats.rimLoss reports (core/cutoff.js rimLossAt).
export const RIM_LOSS_EMITTERS = 4;

// ---- Plate image (host/web/gpu/plate.js) ----

// Exposures in stops of the sidecar previews an EXR plate is rebuilt from, brightest first.
export const EXR_BRACKETS = [0, -4, -8, -12, -16];

// Longest side of the EXR previews; the sidecar box averages larger plates before encoding.
export const EXR_BRACKET_SIZE = 2048;

// A bracket sample at or above this linear value is taken as clipped, since the 8 bit preview holds at most 1.
export const BRACKET_CLIP = 0.9;

// ---- STMap generator (host/web/gpu/stmap.js) ----

// Workgroup size of stmapMain per axis.
export const STMAP_WORKGROUP = 8;
