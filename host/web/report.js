// Help > Report a problem, Help > Copy diagnostics, and the notice after a run that ended unexpectedly (docs/APP.md, Problem reports).
// Gathers the page's part of the diagnostics, asks the shell for its part, and formats both with io/diagnostics.js.
// Nothing is sent by itself: Report a problem opens the issue form in the browser, and the user submits it there.

import { onAction, isNative } from './io/native.js';
import { formatDiagnostics, issueUrl } from './io/diagnostics.js';
import { ROW_SWITCHES, rowOn } from '../../core/switches.js';
import { h } from './ui/dom.js';

// The shell's commands of app/src-tauri/src/report.rs, through the Tauri bridge that only the desktop app defines.
function invoke(cmd, args) {
  const t = /** @type {any} */ (window).__TAURI__;
  if (!t) return Promise.reject(new Error('not running in the desktop app'));
  return t.core.invoke(cmd, args).catch((err) => {
    throw err instanceof Error ? err : new Error(typeof err === 'string' ? err : (err && err.message) || String(err));
  });
}

// The shell's part of the diagnostics, {lines: [[name, value]], log, lastRun: {unclean, note}, names}, or null outside the desktop app.
const shellDiagnostics = () => (isNative() ? invoke('lensed_diagnostics') : Promise.resolve(null));

// What the last run of the app left, {unclean, note}.
const lastRun = () => invoke('lensed_last_run');

// Opens a new issue URL of the Lensed repository in the default browser, or in a new tab outside the desktop app.
async function openIssue(url) {
  if (!isNative()) {
    window.open(url, '_blank', 'noopener');
    return;
  }
  await invoke('lensed_open_issue', { url });
}

// Puts text on the clipboard through the shell, else through the page's clipboard (a Linux desktop without a clipboard program).
async function copyText(text) {
  if (isNative()) {
    try {
      await invoke('lensed_copy_text', { text });
      return;
    } catch {
      // The page's clipboard below takes over.
    }
  }
  await navigator.clipboard.writeText(text);
}

// The last error the status bar showed, and the last one about the native engine.
const seen = { error: '', native: '' };

// Records a status bar message; app.js calls it for every message it shows.
export function noteStatus(message, isError) {
  if (!isError || !message) return;
  seen.error = String(message);
  if (/native/i.test(seen.error)) seen.native = seen.error;
}

// The WebGPU adapter of the page as "vendor architecture description", or "" without WebGPU.
async function webgpuAdapter() {
  try {
    const gpu = /** @type {any} */ (navigator).gpu;
    if (!gpu) return '';
    const adapter = await Promise.race([gpu.requestAdapter({ powerPreference: 'high-performance' }), new Promise((r) => setTimeout(() => r(null), 2000))]);
    const info = adapter && adapter.info;
    return info ? [info.vendor, info.architecture, info.description].filter(Boolean).join(' ') : '';
  } catch {
    return '';
  }
}

// The page's part of the diagnostics.
async function pageState(app) {
  const native = app.viewportEngine?.mode === 'native';
  return {
    viewport: native ? 'native' : 'WebGPU',
    webgpuAdapter: native ? '' : await webgpuAdapter(),
    nativeMessage: seen.native,
    lastError: seen.error,
    window: { width: window.innerWidth, height: window.innerHeight, scale: Math.round(window.devicePixelRatio * 100) / 100 },
    plate: app.plate ? { name: app.plate.name, width: app.plate.width, height: app.plate.height } : null,
    lens: app.doc?.name || '',
    sections: Object.keys(ROW_SWITCHES).filter((key) => rowOn(app.rig || app.doc, key)),
  };
}

// The full diagnostics text.
export async function diagnosticsText(app) {
  const [shell, page] = await Promise.all([shellDiagnostics().catch(() => null), pageState(app)]);
  return formatDiagnostics(shell, page);
}

// Copies the full diagnostics; the status bar confirms.
async function copyDiagnostics(app, status) {
  try {
    await copyText(await diagnosticsText(app));
    status('Copied diagnostics');
  } catch (err) {
    status(`Diagnostics not copied: ${err.message}`, true);
  }
}

// Copies the full diagnostics and opens the issue form with them filled in; `title` names the issue.
async function reportProblem(app, status, title = '') {
  try {
    const text = await diagnosticsText(app);
    let copied = true;
    await copyText(text).catch(() => { copied = false; });
    const { url, shortened } = issueUrl({ diagnostics: text, title });
    await openIssue(url);
    status(shortened && copied ? 'Opened a new issue in the browser; the full diagnostics are on the clipboard' : 'Opened a new issue in the browser');
  } catch (err) {
    status(`Report a problem: ${err.message}`, true);
  }
}

// Shows the notice of a run that ended unexpectedly, with Report and Dismiss; it blocks nothing.
function showNotice(app, status) {
  const notice = h('div', { class: 'last-run-notice', role: 'status' });
  const report = h('button', { class: 'btn', type: 'button', title: 'Opens a new GitHub issue in the browser with the diagnostics filled in' }, 'Report');
  const dismiss = h('button', { class: 'btn flat', type: 'button', title: 'Hides this notice' }, 'Dismiss');
  report.addEventListener('click', () => {
    notice.remove();
    reportProblem(app, status, 'Lensed closed unexpectedly');
  });
  dismiss.addEventListener('click', () => notice.remove());
  notice.append(h('span', {}, 'Lensed closed unexpectedly last time.'), report, dismiss);
  document.body.append(notice);
}

// Subscribes to the Help menu's items and shows the notice when the last run ended unexpectedly.
export function installReport(app, status) {
  onAction('report-problem', () => reportProblem(app, status));
  onAction('copy-diagnostics', () => copyDiagnostics(app, status));
  if (!isNative()) return;
  lastRun().then((last) => {
    if (last && last.unclean) showNotice(app, status);
  }).catch(() => {});
}
