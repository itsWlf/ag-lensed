// @ts-check
// File picker, drag and drop, and downloads.

// The extensions of the lens files the app opens: rigs (json) and prescriptions (pbrt txt, dat, lens, and Zemax zmx).
export const LENS_FILE_TYPES = ['json', 'txt', 'dat', 'lens', 'zmx'];

// The accept list of the Open picker: every type of LENS_FILE_TYPES, which a drop opens too.
export function lensFileAccept() {
  return [...LENS_FILE_TYPES.map((t) => '.' + t), 'application/json', 'text/plain'].join(',');
}

// Opens the system file picker and resolves with the chosen File, or null when canceled.
export function pickFile(accept) {
  return new Promise((resolve) => {
    const input = document.createElement('input');
    input.type = 'file';
    if (accept) input.accept = accept;
    input.addEventListener('change', () => resolve(input.files[0] || null), { once: true });
    input.addEventListener('cancel', () => resolve(null), { once: true });
    input.click();
  });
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

// Calls onFiles(files) for files dropped anywhere on target.
// Adds the class "drop-target" to target while a file drag is over it.
export function installDropZone(target, onFiles) {
  let depth = 0;
  const hasFiles = (e) => Array.from(e.dataTransfer?.types || []).includes('Files');
  target.addEventListener('dragenter', (e) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    depth++;
    target.classList.add('drop-target');
  });
  target.addEventListener('dragover', (e) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = 'copy';
  });
  target.addEventListener('dragleave', () => {
    depth = Math.max(0, depth - 1);
    if (depth === 0) target.classList.remove('drop-target');
  });
  target.addEventListener('drop', (e) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    depth = 0;
    target.classList.remove('drop-target');
    const files = Array.from(e.dataTransfer.files);
    if (files.length) onFiles(files);
  });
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
