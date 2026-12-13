// @ts-check
// Holds the WebAssembly module of the Rust core (engine/lensed-wasm) for the modules of core/.
// A host that cannot read files loads the module and hands it over with installWasm before it calls core; the browser host does so in host/web/wasmLoader.js.
// In Node the first call of wasm() loads the module from disk synchronously, through the package import #lensed-wasm (package.json at the repository root).
// tools/wasm.mjs builds the module, and tests/wasm.test.js fails when it is older than its Rust sources.
// A panic in the module aborts it, which JavaScript sees as a WebAssembly.RuntimeError with no message; the module's panic hook keeps the text, and every call made through wasm() throws it as an Error.

let installed = null;

const GUARDED = Symbol('lensed-wasm guarded');

// Returns the glue's exports with every function, and every method of an exported class, wrapped so a panic is thrown as an Error that carries the panic's location and message.
function guarded(glue) {
  const rethrow = (err) => {
    if (err instanceof WebAssembly.RuntimeError) {
      const text = glue.take_panic();
      if (text) throw new Error(`lensed-wasm: ${text}`, { cause: err });
    }
    throw err;
  };
  const wrap = (fn) => function (...args) {
    try {
      return fn.apply(this, args);
    } catch (err) {
      return rethrow(err);
    }
  };
  const wrapMembers = (target) => {
    for (const [name, d] of Object.entries(Object.getOwnPropertyDescriptors(target))) {
      if (name === 'constructor' || name === 'prototype' || name.startsWith('__') || typeof d.value !== 'function' || !d.configurable) continue;
      Object.defineProperty(target, name, { ...d, value: wrap(d.value) });
    }
  };
  const out = {};
  for (const [name, value] of Object.entries(glue)) {
    if (typeof value !== 'function' || name === 'default' || name === 'initSync') {
      out[name] = value;
    } else if (/^class\s/.test(Function.prototype.toString.call(value))) {
      if (!Object.hasOwn(value, GUARDED)) {
        wrapMembers(value.prototype);
        wrapMembers(value);
        Object.defineProperty(value, GUARDED, { value: true });
      }
      out[name] = value;
    } else {
      out[name] = wrap(value);
    }
  }
  return out;
}

// Takes the module's JavaScript glue after its WebAssembly has been instantiated, and returns its exports as wasm() gives them.
export function installWasm(glue) {
  scratchView = null;
  installed = guarded(glue);
  return installed;
}

// Loads the module from disk in Node: the glue through the package import, and the WebAssembly file beside it.
function loadFromDisk() {
  const builtin = globalThis.process?.getBuiltinModule;
  if (typeof builtin !== 'function') {
    throw new Error('core/wasm.js: the WebAssembly module is not installed (the host calls installWasm at startup)');
  }
  const require = builtin('node:module').createRequire(import.meta.url);
  const gluePath = require.resolve('#lensed-wasm');
  const glue = require(gluePath);
  glue.initSync({ module: builtin('node:fs').readFileSync(gluePath.replace(/\.js$/, '_bg.wasm')) });
  return guarded(glue);
}

// Returns the module's exports, loading it from disk first in Node when no host installed it.
export function wasm() {
  if (installed === null) installed = loadFromDisk();
  return installed;
}

let scratchView = null;

// Returns the module's scratch block as a Float64Array: a call that returns several numbers writes them there, and its caller reads them before the next call.
// The view is made again when the module's memory has grown, which detaches the old one.
export function scratch() {
  if (scratchView === null || scratchView.byteLength === 0) {
    const w = wasm();
    scratchView = new Float64Array(w.wasm_memory().buffer, w.scratch_ptr(), w.scratch_len());
  }
  return scratchView;
}
