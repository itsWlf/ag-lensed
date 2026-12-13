// Entry module of the page (index.html): starts the warm up of the engine, installs the WebAssembly module of the Rust core, then loads the app.
// The modules of core/ call the Rust core, so it has to be installed before host/web/app.js and its imports are evaluated.
// A module, the WebAssembly file, or the app's start that fails is shown in the status line as an error (startFailed).

// The engine's module, device, and pipelines load while the core module and the app's modules do (host/web/gpu/wasmEngine.js warmUp).
if (typeof navigator === 'object' && navigator.gpu) import('./gpu/wasmEngine.js').then((m) => m.warmUp(), () => {});

// Shows why the page did not start in the status line, which index.html draws before any module runs.
export function startFailed(err) {
  console.error(err);
  const el = typeof document === 'object' ? document.getElementById('status-msg') : null;
  if (!el) return;
  el.textContent = `The app did not start: ${err?.message || err}. Reload the page to try again.`;
  el.title = el.textContent;
  el.classList.add('error');
}

try {
  const { loadWasm } = await import('./wasmLoader.js');
  await loadWasm();
  await import('./app.js');
} catch (err) {
  startFailed(err);
}
