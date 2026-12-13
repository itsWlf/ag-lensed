// Documentation text for every control of the app, keyed by doc key.
// The tooltip of a control and its line in the reference come from the same entry here, so the two cannot disagree.
// A control names its entry with the `doc` attribute of h() (ui/dom.js), the `doc` option of scrub() (ui/scrub.js), docKey(), or a data-doc attribute in index.html.
// A doc key is the rig path when the control edits one rig field, with [] standing for an array index (lens.surfaces[].radius), and a dotted name otherwise (top.open, viewport.fit).
// A group of controls takes the key group.<key>, the key given to group() in ui/layout.js.
// Labels, kinds, ranges, options, and where each control sits come from host/web/docs/controls.json, which tools/doccheck.mjs writes from the running page.

import { TEXT as APP } from './text/app.js';
import { TEXT as VIEWPORT } from './text/viewport.js';
import { TEXT as QUICK } from './text/quick.js';
import { TEXT as SOURCES } from './text/sources.js';
import { TEXT as RIG } from './text/rig.js';
import { TEXT as FLARE } from './text/flare.js';
import { TEXT as LENS } from './text/lens.js';
import { TEXT as RENDER } from './text/render.js';
import { TEXT as LIBRARY } from './text/library.js';

// Each part of the app, in the order the reference lists them, with the text of its controls.
export const PARTS = [
  { id: 'app', title: 'Top bar and shortcuts', text: APP },
  { id: 'lens', title: 'Lens view and map', text: LENS },
  { id: 'quick', title: 'Quick tab', text: QUICK },
  { id: 'sources', title: 'Sources tab', text: SOURCES },
  { id: 'viewport', title: 'Viewport and player', text: VIEWPORT },
  { id: 'rig', title: 'Rig: lens and camera', text: RIG },
  { id: 'flare', title: 'Rig: flare and sensor effects', text: FLARE },
  { id: 'render', title: 'Render', text: RENDER },
  { id: 'library', title: 'Library', text: LIBRARY },
];

export const DOCS = {};
for (const part of PARTS) {
  for (const [key, text] of Object.entries(part.text)) {
    if (key in DOCS) throw new Error(`doc key ${key} is defined twice`);
    DOCS[key] = text;
  }
}

// Returns the part a doc key belongs to.
export function partOf(key) {
  return PARTS.find((p) => key in p.text)?.id ?? null;
}

// Returns a key with every numeric path segment written as [], the form doc keys take for array indices.
export function docKeyOf(path) {
  return path.replace(/\.\d+(?=\.|$)/g, '[]');
}

// Returns the tooltip text of a doc key, or an empty string for a key with no entry.
export function tip(key) {
  return DOCS[key] ?? DOCS[docKeyOf(key)] ?? '';
}

// Sets the tooltip of every element under root that names a doc key and has no tooltip of its own.
export function applyDocs(root) {
  for (const el of root.querySelectorAll('[data-doc]')) {
    if (!el.title) el.title = tip(el.dataset.doc);
  }
}

// Word limits of the text rules: a group gets one sentence of 20 words at most, a control one line of 25.
export const GROUP_WORDS = 20;
export const CONTROL_WORDS = 25;

// Words the text rules leave out of user facing text.
const BANNED = ['real', 'true', 'honest', 'beautiful', 'powerful', 'simply', 'just', 'workhorse', 'great for'];
// Phrases that start a consequence clause or narrate history.
const CLAUSES = ['so that', 'which means', 'because', 'used to', 'no longer', 'was renamed', 'until '];

// Returns the problems of one entry against the text rules, as sentences; an empty list means none.
export function docProblems(key, text) {
  const problems = [];
  if (typeof text !== 'string' || !text.trim()) return [`${key}: no text`];
  const words = text.trim().split(/\s+/).length;
  const limit = key.startsWith('group.') && !key.endsWith('.switch') ? GROUP_WORDS : CONTROL_WORDS;
  if (words > limit) problems.push(`${key}: ${words} words, over ${limit}`);
  if (/[\u2013\u2014]/.test(text)) problems.push(`${key}: em or en dash`);
  if (!/[.?!)]$/.test(text.trim())) problems.push(`${key}: does not end with a full stop`);
  const lower = ` ${text.toLowerCase().replace(/[^a-z0-9 ]+/g, ' ')} `;
  for (const word of BANNED) if (lower.includes(` ${word} `)) problems.push(`${key}: uses "${word}"`);
  for (const phrase of CLAUSES) if (text.toLowerCase().includes(phrase)) problems.push(`${key}: uses "${phrase.trim()}"`);
  return problems;
}
