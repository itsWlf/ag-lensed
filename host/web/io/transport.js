// @ts-check
// Carries the page's API requests, with one interface and two backends (docs/APP.md, Routes).
// In a browser every request goes to serve.py over HTTP, as fetch sends it.
// In the desktop shell a request with a JSON body, or none, and a JSON answer goes through the shell's lensed_api command; a request with a binary body or a binary answer goes over HTTP to the shell's own server, which serves the page.
// request(url, init) takes what fetch takes and resolves to a Response in both backends, so a call site reads the answer the same way in both.

import { isNative, browse as nativeBrowse, onSidecarStatus } from './native.js';

// Routes whose body or answer is binary, by method: these stay on HTTP in the shell.
const BINARY = new Set([
  'POST /api/upload',
  'POST /api/exr/write',
  'POST /api/exr/preview',
  'GET /api/video/frame',
  'GET /api/link/view',
  'GET /api/lenses/thumb',
  'GET /api/lenses/file',
  'POST /api/packs/install',
]);

// Name of the answer header that holds how many times the shell has started Python, present on answers that came from it.
export const PYTHON_HEADER = 'X-Lensed-Python';

function aborted() {
  return new DOMException('The request was aborted', 'AbortError');
}

// Sends one JSON request through the lensed_api command and resolves to a Response with the answer's status and JSON body.
function command(method, url, init) {
  const body = typeof init.body === 'string' ? JSON.parse(init.body) : null;
  const call = /** @type {any} */ (window).__TAURI__.core.invoke('lensed_api', { method, target: url, body }).then((answer) => {
    const headers = { 'Content-Type': 'application/json' };
    if (answer.python !== null && answer.python !== undefined) headers[PYTHON_HEADER] = String(answer.python);
    return new Response(JSON.stringify(answer.body), { status: answer.status, headers });
  }, (err) => {
    throw new TypeError(typeof err === 'string' ? err : (err && err.message) || 'the shell did not answer');
  });
  const signal = init.signal;
  if (!signal) return call;
  if (signal.aborted) return Promise.reject(aborted());
  return new Promise((resolve, reject) => {
    const onAbort = () => reject(aborted());
    signal.addEventListener('abort', onAbort, { once: true });
    call.then(resolve, reject).finally(() => signal.removeEventListener('abort', onAbort));
  });
}

export const transport = {
  // "native" inside the desktop shell, "http" in a browser.
  get kind() {
    return isNative() ? 'native' : 'http';
  },

  // Sends a request and resolves to its Response; url is a path on the page's origin and init is a fetch init.
  request(url, init = {}) {
    if (!isNative()) return fetch(url, init);
    const method = (init.method || 'GET').toUpperCase();
    const route = String(url).split('?')[0];
    if (!route.startsWith('/api/') || BINARY.has(`${method} ${route}`)) return fetch(url, init);
    if (init.body !== undefined && init.body !== null && typeof init.body !== 'string') return fetch(url, init);
    return command(method, url, init);
  },

  // The URL of a route for an element that loads it itself, such as an image.
  url(path) {
    return path;
  },

  // Opens the shell's file dialog and resolves to the chosen absolute path, or null when it was canceled; null in a browser, where the caller asks serve.py (sidecar.browse).
  // kind is exr, usd, video, source (images and videos together), or folder.
  nativeBrowse(kind) {
    return isNative() ? nativeBrowse(kind) : null;
  },

  // Subscribes fn to the steps of the shell starting Python: {state, message}, state one of starting, running, failed.
  // Returns an unsubscribe function; in a browser nothing is subscribed.
  onStatus(fn) {
    return onSidecarStatus(fn);
  },
};
