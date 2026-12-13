// @ts-check
// Scene files and lens presets on disk (docs/SCENE.md, Scene files and Lens presets): the file table of a saved scene, the lookup of its files when it opens, and the lens sections a preset carries.
// Pure module: no DOM, no fetch; the caller passes the function that says which files exist.

// The extension a saved scene gets, and the one a saved lens preset gets.
export const SCENE_EXTENSION = '.lensedscene.json';
export const PRESET_EXTENSION = '.lens.json';

// The rig sections a lens preset holds whole (docs/SCENE.md, Lens presets).
export const PRESET_SECTIONS = ['lens', 'iris', 'starburst', 'glare', 'lensBlur', 'edgeScatter', 'contamination'];

// True for an absolute path: a Windows drive path, a UNC path, or a POSIX path.
export function isAbsolutePath(path) {
  return /^[A-Za-z]:[\\/]/.test(path) || /^[\\/]{2}[^\\/]/.test(path) || path.startsWith('/');
}

// The root and the components of an absolute path, with . and .. resolved; windows says whether its names compare without case.
function splitAbsolute(path) {
  const text = String(path).replace(/\\/g, '/');
  let root;
  let rest;
  let windows = false;
  if (/^[A-Za-z]:\//.test(text)) {
    root = text.slice(0, 3);
    rest = text.slice(3);
    windows = true;
  } else if (/^\/\/[^/]/.test(text)) {
    const m = /^\/\/[^/]+\/[^/]*\/?/.exec(text);
    root = m ? m[0].replace(/\/?$/, '/') : text;
    rest = m ? text.slice(m[0].length) : '';
    windows = true;
  } else {
    root = '/';
    rest = text.slice(1);
  }
  const parts = [];
  for (const part of rest.split('/')) {
    if (!part || part === '.') continue;
    if (part === '..') parts.pop();
    else parts.push(part);
  }
  return { root, parts, windows };
}

// The separator a path is written with: a backslash when it holds one and no slash, else a slash.
function separatorOf(path) {
  return path.includes('\\') && !path.includes('/') ? '\\' : '/';
}

// The folder of a file path, written as the path is.
export function dirName(path) {
  const i = Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\'));
  if (i < 0) return '';
  // The root of a drive or of a POSIX path keeps its separator.
  if (i === 0 || (i === 2 && /^[A-Za-z]:/.test(path))) return path.slice(0, i + 1);
  return path.slice(0, i);
}

// The last component of a path.
export function baseName(path) {
  return String(path).split(/[\\/]/).pop() || '';
}

// A relative path joined to an absolute folder, with . and .. resolved and the folder's separator; an absolute `rel` is returned as it is.
export function joinPath(dir, rel) {
  if (isAbsolutePath(rel)) return rel;
  const sep = separatorOf(dir);
  const { root, parts } = splitAbsolute(`${dir.replace(/[\\/]+$/, '')}/${rel}`);
  return (root + parts.join('/')).replace(/\//g, sep);
}

// The path of `to` from the folder `fromDir`, written with slashes, or null when the two are on different drives or either is relative.
export function relativePath(fromDir, to) {
  if (!isAbsolutePath(fromDir) || !isAbsolutePath(to)) return null;
  const a = splitAbsolute(fromDir);
  const b = splitAbsolute(to);
  const same = (x, y) => (a.windows ? x.toLowerCase() === y.toLowerCase() : x === y);
  if (a.windows !== b.windows || !same(a.root, b.root)) return null;
  let k = 0;
  while (k < a.parts.length && k < b.parts.length && same(a.parts[k], b.parts[k])) k++;
  const up = a.parts.slice(k).map(() => '..');
  const rel = [...up, ...b.parts.slice(k)].join('/');
  return rel || '.';
}

// The value at a JSON pointer, or undefined.
export function getPointer(doc, pointer) {
  let at = doc;
  for (const key of pointer.split('/').slice(1)) {
    if (at === null || typeof at !== 'object') return undefined;
    at = at[key.replace(/~1/g, '/').replace(/~0/g, '~')];
  }
  return at;
}

// Sets the value at a JSON pointer whose parent exists; returns whether it did.
export function setPointer(doc, pointer, value) {
  const keys = pointer.split('/').slice(1).map((k) => k.replace(/~1/g, '/').replace(/~0/g, '~'));
  const last = keys.pop();
  let at = doc;
  for (const key of keys) {
    if (at === null || typeof at !== 'object') return false;
    at = at[key];
  }
  if (at === null || typeof at !== 'object' || last === undefined) return false;
  at[last] = value;
  return true;
}

// What each kind of path field names, for the report of a missing file.
const FIELD_KINDS = [
  [/^\/inputs\/plate\/path$/, 'plate'],
  [/^\/inputs\/sequence\/pattern$/, 'sequence'],
  [/^\/inputs\/depth\/layers\/\d+\/path$/, 'depth layer'],
  [/^\/rig\/sources\/usd\/path$/, 'USD stage'],
];

// The kind of file a path field names: plate, sequence, depth layer, or USD stage.
export function fieldKind(field) {
  return FIELD_KINDS.find(([re]) => re.test(field))?.[1] || 'file';
}

// The path fields of a scene that name footage on disk, as [{field, path}] with JSON pointers: the plate or sequence, each depth layer, and the USD stage of an inline rig.
export function fileRefs(scene) {
  const refs = [];
  const add = (field, path) => {
    if (typeof path === 'string' && path) refs.push({ field, path });
  };
  const inputs = scene?.inputs;
  if (inputs?.plate) add('/inputs/plate/path', inputs.plate.path);
  if (inputs?.sequence) add('/inputs/sequence/pattern', inputs.sequence.pattern);
  (inputs?.depth?.layers || []).forEach((layer, i) => add(`/inputs/depth/layers/${i}/path`, layer?.path));
  if (scene?.rig && typeof scene.rig.path !== 'string') add('/rig/sources/usd/path', scene.rig.sources?.usd?.path);
  return refs;
}

// The scene with its file table: one entry per footage path, the path as the session holds it and the path from the folder of `scenePath`, null when there is none (docs/SCENE.md, files).
export function withFileTable(scene, scenePath) {
  const dir = scenePath ? dirName(scenePath) : '';
  const files = fileRefs(scene).map(({ field, path }) => ({ field, path, relative: dir ? relativePath(dir, path) : null }));
  const out = { ...scene };
  if (files.length) out.files = files;
  else delete out.files;
  return out;
}

// Finds the footage of an opened scene: for each entry of its file table (or each path field of a scene without one), the path from the scene file's folder first, then the absolute path.
// exists(paths) resolves to one boolean per path.
// Resolves to {scene, found, missing}: scene is a copy with each found path written into its field and without the file table; found lists {field, path, from} with from "relative" or "absolute"; missing lists {field, kind, path, relative, name}.
export async function resolveFiles(scene, scenePath, exists) {
  const out = structuredClone(scene);
  const table = Array.isArray(scene.files) ? scene.files : null;
  delete out.files;
  const dir = scenePath ? dirName(scenePath) : '';
  const entries = (table || fileRefs(scene).map(({ field, path }) => ({ field, path, relative: null })))
    .filter((e) => e && typeof e.field === 'string' && getPointer(out, e.field) !== undefined);
  const candidates = entries.map((e) => {
    const list = [];
    if (dir && typeof e.relative === 'string' && e.relative) list.push({ path: joinPath(dir, e.relative), from: 'relative' });
    const current = getPointer(out, e.field);
    for (const p of [e.path, current]) {
      if (typeof p !== 'string' || !p || list.some((c) => c.path === p)) continue;
      // A relative path of a scene saved without a file table is looked up from the scene file's folder too.
      if (!isAbsolutePath(p) && dir) list.push({ path: joinPath(dir, p), from: 'relative' });
      list.push({ path: p, from: 'absolute' });
    }
    return list;
  });
  const flat = candidates.flat().map((c) => c.path);
  const answers = flat.length ? await exists(flat) : [];
  const found = [];
  const missing = [];
  let k = 0;
  entries.forEach((e, i) => {
    const list = candidates[i];
    const hit = list.findIndex((_, j) => answers[k + j] === true);
    k += list.length;
    if (hit >= 0) {
      setPointer(out, e.field, list[hit].path);
      found.push({ field: e.field, path: list[hit].path, from: list[hit].from });
    } else {
      const path = typeof e.path === 'string' && e.path ? e.path : getPointer(out, e.field);
      missing.push({ field: e.field, kind: fieldKind(e.field), path, relative: e.relative ?? null, name: baseName(path) });
    }
  });
  return { scene: out, found, missing };
}

// Splits a scene's inputs into what can be opened now and what is held back because a file is missing: the plate or sequence when its file is missing, and all the depth layers when one of them is.
// Returns {open, held}, each an inputs object or null.
export function splitInputs(inputs, missing) {
  if (!inputs) return { open: null, held: null };
  const fields = new Set(missing.map((m) => m.field));
  const open = {};
  const held = {};
  if (inputs.plate) (fields.has('/inputs/plate/path') ? held : open).plate = inputs.plate;
  if (inputs.sequence) (fields.has('/inputs/sequence/pattern') ? held : open).sequence = inputs.sequence;
  if (inputs.depth) {
    const gone = (inputs.depth.layers || []).some((_, i) => fields.has(`/inputs/depth/layers/${i}/path`));
    (gone ? held : open).depth = inputs.depth;
  }
  const orNull = (o) => (Object.keys(o).length ? o : null);
  return { open: orNull(open), held: orNull(held) };
}

// The inputs a scene file saves: the session's inputs, with each part the session does not have filled from the held inputs of a scene whose files were missing.
export function mergeHeld(inputs, held) {
  if (!held) return inputs;
  const out = { ...(inputs || {}) };
  if (!out.plate && !out.sequence) {
    if (held.plate) out.plate = held.plate;
    else if (held.sequence) out.sequence = held.sequence;
  }
  if (!out.depth && held.depth) out.depth = held.depth;
  return Object.keys(out).length ? out : null;
}

// A lens preset from a rig document: its name and meta, the sections of PRESET_SECTIONS, and the per ghost edits (ghosts.overrides); no sensor, camera, sources, depth of field, flicker, render, or animation.
export function lensPreset(doc) {
  const preset = { lensed: doc.lensed, name: doc.name || '' };
  if (doc.meta && typeof doc.meta === 'object') {
    preset.meta = structuredClone(doc.meta);
    delete preset.meta.writtenBy;
  }
  for (const key of PRESET_SECTIONS) {
    if (doc[key] !== undefined) preset[key] = structuredClone(doc[key]);
  }
  preset.ghosts = { overrides: structuredClone(doc.ghosts?.overrides || {}) };
  return preset;
}

// True for a rig file written by lensPreset: it holds a lens and no sensor, camera, sources, or render section.
export function isLensPreset(json) {
  return !!(json && typeof json === 'object' && json.lens && json.kind === undefined && json.sensor === undefined && json.camera === undefined && json.sources === undefined && json.render === undefined);
}

// The rig document with a preset's lens put in: its name, meta, PRESET_SECTIONS, and ghosts.overrides replace the document's; every other section stays (docs/SCENE.md, Lens presets).
// A section the preset leaves out keeps the document's value, except the ghost edits, which belong to the lens they were made on and are cleared.
// `file` names the preset file, recorded in meta.file.
export function applyLensPreset(doc, preset, file = null) {
  const out = structuredClone(doc);
  out.name = preset.name || out.name;
  delete out.meta;
  if (preset.meta && typeof preset.meta === 'object') out.meta = structuredClone(preset.meta);
  if (file) out.meta = { ...(out.meta || {}), file };
  for (const key of PRESET_SECTIONS) {
    if (preset[key] !== undefined) out[key] = structuredClone(preset[key]);
  }
  out.ghosts = { ...(out.ghosts || {}), overrides: structuredClone(preset.ghosts?.overrides || {}) };
  return out;
}

// A file name made from a document name: characters other than letters, digits, dot, underscore, and hyphen become underscores.
export function fileStem(name, fallback = 'untitled') {
  return String(name || '').trim().replace(/[^\w.-]+/g, '_') || fallback;
}
