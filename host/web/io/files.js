// @ts-check
// File picker and downloads.

// The extensions of the lens files the app opens: rigs (json) and prescriptions (pbrt txt, dat, lens, and Zemax zmx).
export const LENS_FILE_TYPES = ['json', 'txt', 'dat', 'lens', 'zmx'];

// The accept list of the Open picker: every type of LENS_FILE_TYPES.
export function lensFileAccept() {
  return [...LENS_FILE_TYPES.map((t) => '.' + t), 'application/json', 'text/plain'].join(',');
}

// Opens the system file picker and resolves with the chosen File, or null when canceled.
export async function pickFile(accept) {
  return (await pickFiles(accept, false))[0] || null;
}

// Opens the system file picker and resolves with the chosen Files, none when canceled.
export function pickFiles(accept, multiple = true) {
  return new Promise((resolve) => {
    const input = document.createElement('input');
    input.type = 'file';
    if (accept) input.accept = accept;
    input.multiple = multiple;
    input.addEventListener('change', () => resolve([...input.files]), { once: true });
    input.addEventListener('cancel', () => resolve([]), { once: true });
    input.click();
  });
}

// Opens the desktop shell's file dialog on the given extensions, and resolves with the chosen absolute path, or null when canceled.
export async function pickPath(name, extensions) {
  const path = await /** @type {any} */ (window).__TAURI__.core.invoke('plugin:dialog|open', { options: { directory: false, multiple: false, filters: [{ name, extensions }] } });
  return path || null;
}

// Saves text as a download with the given file name.
export function downloadText(name, text, type = 'application/json') {
  const url = URL.createObjectURL(new Blob([text], { type }));
  const a = document.createElement('a');
  a.href = url;
  a.download = name;
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

// Returns the lowercase extension of a file name without the dot.
export function extension(name) {
  const i = name.lastIndexOf('.');
  return i < 0 ? '' : name.slice(i + 1).toLowerCase();
}

// Cleans a path typed or pasted by the user: trims whitespace and removes one pair of surrounding quotes.
// Windows Explorer's "Copy as path" wraps the path in double quotes, and macOS Finder can add single quotes.
// A file:// URL is turned into a plain path.
export function cleanPath(text) {
  let path = String(text ?? '').trim();
  if (path.length >= 2 && (path[0] === '"' || path[0] === "'") && path[path.length - 1] === path[0]) {
    path = path.slice(1, -1).trim();
  }
  if (/^file:\/\//i.test(path)) {
    path = decodeURIComponent(path.replace(/^file:\/\/(localhost)?/i, ''));
    // A Windows file URL keeps a slash before the drive letter.
    if (/^\/[A-Za-z]:/.test(path)) path = path.slice(1);
  }
  return path;
}

// Returns a file name without its extension.
export function stem(name) {
  const base = name.split(/[\\/]/).pop();
  const i = base.lastIndexOf('.');
  return i <= 0 ? base : base.slice(0, i);
}
