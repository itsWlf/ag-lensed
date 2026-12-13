// Loads the WebAssembly module of the Rust core (host/web/wasm/, built by tools/wasm.mjs) in the page and installs it for the modules of core/ (core/wasm.js).

import init, * as glue from './wasm/lensed_wasm.js';
import { installWasm } from '../../core/wasm.js';

let loading = null;

// Fetches and instantiates the module once and resolves to its exports; every later call returns the same promise.
export function loadWasm() {
  loading ??= init().then(() => installWasm(glue));
  return loading;
}
