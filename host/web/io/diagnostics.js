// @ts-check
// The diagnostics text of Help > Copy diagnostics and Help > Report a problem, and the link of a prefilled GitHub issue (docs/APP.md, Problem reports).
// Pure module, no DOM: host/web/report.js gathers the page's part, the shell gives its part (app/src-tauri/src/report.rs, lensed_diagnostics), and these functions format them.
// Every path in the text is reduced to its file name, and the user names the shell lists are replaced with <user>.

// The new issue page of the public repository and its issue form (.github/ISSUE_TEMPLATE/bug_report.yml).
export const ISSUE_URL = 'https://github.com/sethgjosephson/lensed/issues/new';
export const ISSUE_TEMPLATE = 'bug_report.yml';

// The longest issue link, in characters.
export const URL_LIMIT = 2000;

// The line that ends diagnostics shortened to fit the link.
export const SHORTENED = '[Shortened to fit the link. Help > Copy diagnostics copies the full text.]';

// Characters that end a word of a path in a text.
const STOP = /[\s"'<>|`,;()[\]{}]/;
// Characters no path crosses.
const HARD_STOP = /["<>|`\r\n\t]/;
// Characters that may come right before a POSIX path.
const POSIX_OPEN = /[\s"'([=<`,]/;
// The encoded separators, colon, and space of a path in a query string.
const ENCODED = { '%2F': '/', '%3A': ':', '%5C': '\\', '%20': ' ' };

// The kind of path that starts at text[i] ("windows", "unc", "tilde", "posix"), or null.
function pathStart(text, i) {
  const rest = text.slice(i, i + 3);
  const prev = i > 0 ? text[i - 1] : '';
  if (/^[A-Za-z]:[\\/]/.test(rest) && !/[\p{L}\p{N}]/u.test(prev)) return 'windows';
  if (/^\\\\[A-Za-z0-9]/.test(rest) && prev !== '\\') return 'unc';
  const open = prev === '' || POSIX_OPEN.test(prev) || /file:\/\/$/i.test(text.slice(Math.max(0, i - 7), i));
  if (open && rest.startsWith('~/')) return 'tilde';
  if (open && /^\/[A-Za-z0-9._~]/.test(rest)) return 'posix';
  return null;
}

// The length of the path that starts at text[i], or 0 when none starts there.
// Folder names may hold spaces, commas, quotes, and brackets, so a path runs to the last separator before the line's end, the next path, or the next URL, and then to the end of that word.
function pathAt(text, i) {
  const kind = pathStart(text, i);
  if (!kind) return 0;
  const rest = text.slice(i);
  const run = (s) => {
    const m = STOP.exec(s);
    return m ? m.index : s.length;
  };
  const end = run(rest);
  if (kind === 'posix' && !rest.slice(1, end).includes('/')) return 0;
  let limit = end;
  while (limit < rest.length && !HARD_STOP.test(rest[limit])) {
    if (STOP.test(rest[limit - 1]) && (pathStart(text, i + limit) || /^[A-Za-z][A-Za-z0-9+.-]*:\/\//.test(rest.slice(limit, limit + 24)))) break;
    limit += 1;
  }
  const span = rest.slice(0, limit);
  const last = kind === 'windows' || kind === 'unc' ? Math.max(span.lastIndexOf('\\'), span.lastIndexOf('/')) : span.lastIndexOf('/');
  return Math.max(end, last + 1 + run(span.slice(last + 1)));
}

// The short form of one path: its file name, or "~" for a home folder itself.
function shortPath(path) {
  const trimmed = path.replace(/[.:!?]+$/, '');
  const tail = path.slice(trimmed.length);
  const parts = trimmed.split(/[\\/]/).filter(Boolean);
  if (!parts.length) return path;
  const parent = parts.length >= 2 ? parts[parts.length - 2].toLowerCase() : '';
  return (parent === 'users' || parent === 'home' ? '~' : parts[parts.length - 1]) + tail;
}

// Replaces every whole word occurrence of each name with <user>, ignoring case, longest name first.
function removeNames(text, names) {
  let out = text;
  for (const name of [...(names || [])].sort((a, b) => String(b).length - String(a).length)) {
    if (typeof name !== 'string' || name.length < 2) continue;
    const escaped = name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    out = out.replace(new RegExp(`(?<![\\p{L}\\p{N}])${escaped}(?![\\p{L}\\p{N}])`, 'giu'), '<user>');
  }
  return out;
}

// Reduces every path in text to its file name (Windows drive and UNC paths, POSIX paths of two or more parts, ~/ paths), then replaces the user names `names` with <user>.
/** @param {string} text @param {string[]} [names] */
export function reducePaths(text, names = []) {
  let out = '';
  let i = 0;
  const s = String(text ?? '').replace(/%(?:2F|3A|5C|20)/gi, (c) => ENCODED[c.toUpperCase()]);
  while (i < s.length) {
    const len = pathAt(s, i);
    if (len > 0) {
      out += shortPath(s.slice(i, i + len));
      i += len;
    } else {
      out += s[i];
      i += 1;
    }
  }
  return removeNames(out, names);
}

// The extension of a file name with its dot, lower case, or "" when it has none.
function extensionOf(name) {
  const m = /\.([A-Za-z0-9]{1,8})$/.exec(String(name || ''));
  return m ? `.${m[1].toLowerCase()}` : '';
}

// The page's lines: [name, value] pairs from what the page knows.
// page: {viewport: 'native' or 'WebGPU', webgpuAdapter, nativeMessage, lastError, window: {width, height, scale}, plate: {name, width, height} or null, lens, sections: [row keys]}.
/** @param {any} page */
export function pageLines(page) {
  const lines = [];
  lines.push(['Viewport', page.viewport || 'unknown']);
  if (page.webgpuAdapter) lines.push(['WebGPU adapter', page.webgpuAdapter]);
  if (page.nativeMessage) lines.push(['Last native message', page.nativeMessage]);
  if (page.lastError && page.lastError !== page.nativeMessage) lines.push(['Last error', page.lastError]);
  if (page.window) lines.push(['Window', `${Math.round(page.window.width)} x ${Math.round(page.window.height)} at ${Number(page.window.scale || 1)}x`]);
  const plate = page.plate;
  lines.push(['Plate', plate ? `${extensionOf(plate.name) || 'no extension'}, ${plate.width} x ${plate.height}` : 'none']);
  lines.push(['Lens', page.lens || 'untitled']);
  const sections = page.sections || [];
  lines.push(['Sections on', sections.length ? `${sections.length} (${sections.join(', ')})` : '0']);
  return lines;
}

// The whole diagnostics text: the shell's lines with the page's lines before the Python lines, the last run, and the end of the log.
// shell: {lines: [[name, value]], log, lastRun: {unclean, note}, names} as lensed_diagnostics returns it, or null outside the desktop app.
/** @param {any} shell @param {any} page */
export function formatDiagnostics(shell, page) {
  const shellLines = (shell && shell.lines) || [['Lensed', 'web version']];
  const at = shellLines.findIndex(([name]) => String(name).startsWith('Python'));
  const split = at < 0 ? shellLines.length : at;
  const lines = [...shellLines.slice(0, split), ...pageLines(page), ...shellLines.slice(split)];
  const out = lines.map(([name, value]) => `${name}: ${String(value).replace(/\s*\n\s*/g, ' ')}`);
  const last = shell && shell.lastRun;
  if (last && last.unclean) out.push('Last run: closed unexpectedly');
  if (last && last.note) out.push('Crash note:', ...String(last.note).trim().split('\n').map((l) => `  ${l}`));
  if (shell) {
    const log = String(shell.log || '').trim();
    out.push(log ? 'Log (last 20 lines):' : 'Log: empty', ...(log ? log.split('\n') : []));
  }
  return reducePaths(out.join('\n'), (shell && shell.names) || []);
}

// The value of the line `name` of a diagnostics text, or "".
/** @param {string} text @param {string} name */
export function lineValue(text, name) {
  const prefix = `${name}: `;
  const line = String(text).split('\n').find((l) => l.startsWith(prefix));
  return line ? line.slice(prefix.length) : '';
}

// The link that opens the issue form with its fields filled: version, operating system, GPU, where, and the diagnostics, shortened by whole lines from the end until the link fits `limit`.
// Resolves to {url, shortened}; the parameters are the form's field ids (GitHub, "Syntax for GitHub's form schema", the id key).
/** @param {{diagnostics: string, title?: string, where?: string}} report @param {number} [limit] */
export function issueUrl(report, limit = URL_LIMIT) {
  const text = String(report.diagnostics || '');
  const gpu = [lineValue(text, 'GPU'), lineValue(text, 'Driver') && `driver ${lineValue(text, 'Driver')}`, lineValue(text, 'Backend')].filter(Boolean).join(', ') || lineValue(text, 'WebGPU adapter');
  const fields = [
    ['template', ISSUE_TEMPLATE],
    ['title', report.title || ''],
    ['where', report.where || 'Desktop app'],
    ['version', lineValue(text, 'Lensed')],
    ['os', lineValue(text, 'OS')],
    ['gpu', gpu],
  ].filter(([, v]) => v);
  const build = (diagnostics) => `${ISSUE_URL}?${[...fields, ...(diagnostics ? [['diagnostics', diagnostics]] : [])].map(([k, v]) => `${k}=${encodeURIComponent(v)}`).join('&')}`;
  let url = build(text);
  if (url.length <= limit) return { url, shortened: false };
  const lines = text.split('\n');
  while (lines.length) {
    lines.pop();
    url = build(lines.length ? `${lines.join('\n')}\n${SHORTENED}` : SHORTENED);
    if (url.length <= limit) return { url, shortened: true };
  }
  return { url: build(''), shortened: true };
}
