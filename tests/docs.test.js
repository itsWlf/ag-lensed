// Documentation text (host/web/docs/index.js): every entry follows the text rules, and every doc key the app names has an entry.
// tools/doccheck.mjs checks the running page; this test reads the source, so a key named in a state the headless page does not reach is still checked.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

import { DOCS, docProblems, tip } from '../host/web/docs/index.js';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');

function files(dir, out = []) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) files(p, out);
    else if (/\.(js|html)$/.test(name)) out.push(p);
  }
  return out;
}

// Returns every literal doc key named in the source: doc: 'key', docKey(el, 'key'), and data-doc="key"; keys built from a template are left out.
function namedKeys() {
  const keys = new Map();
  const patterns = [/\bdoc:\s*'([^'$]+)'/g, /\bdoc:\s*"([^"$]+)"/g, /docKey\([^,]+,\s*'([^'$]+)'/g, /data-doc="([^"$]+)"/g];
  for (const file of [...files(join(ROOT, 'host/web')), join(ROOT, 'index.html')]) {
    if (file.includes(`${join('host', 'web', 'docs')}`)) continue;
    const text = readFileSync(file, 'utf8');
    for (const re of patterns) for (const m of text.matchAll(re)) keys.set(m[1], file);
  }
  return keys;
}

test('every documentation entry follows the text rules', () => {
  const problems = Object.entries(DOCS).flatMap(([k, t]) => docProblems(k, t));
  assert.deepEqual(problems, []);
});

test('every doc key named in the source has an entry', () => {
  const missing = [...namedKeys()].filter(([k]) => !tip(k)).map(([k, f]) => `${k} (${f.slice(ROOT.length + 1)})`);
  assert.deepEqual(missing, []);
});

test('doc keys write array indices as []', () => {
  const bad = Object.keys(DOCS).filter((k) => /\.\d+(\.|$)/.test(k));
  assert.deepEqual(bad, []);
});

test('depthOfField.fill has a rig panel switch in the depth of field group, a tooltip, and a control entry', () => {
  const controls = JSON.parse(readFileSync(join(ROOT, 'host/web/docs/controls.json'), 'utf8'));
  assert.deepEqual(controls['depthOfField.fill'], { label: 'fill', kind: 'switch', scope: 'main', pane: 'pane-rig', group: 'depthOfField' });
  assert.ok(tip('depthOfField.fill'), 'the tooltip text');
  assert.match(readFileSync(join(ROOT, 'host/web/panes/rigPanel.js'), 'utf8'), /\['fill', docBool\('depthOfField\.fill', \{ doc: 'depthOfField\.fill' \}\)\]/);
});

test('depthOfField.extendEdges has a rig panel switch after plate overscan, a tooltip, and a control entry', () => {
  const controls = JSON.parse(readFileSync(join(ROOT, 'host/web/docs/controls.json'), 'utf8'));
  assert.deepEqual(controls['depthOfField.extendEdges'], { label: 'extend edges', kind: 'switch', scope: 'main', pane: 'pane-rig', group: 'depthOfField' });
  assert.equal(tip('depthOfField.extendEdges'), "Repeats the plate's edge pixels past its edges as far as the blur reaches.");
  assert.match(readFileSync(join(ROOT, 'host/web/panes/rigPanel.js'), 'utf8'), /\['plate overscan', [^\n]*\n\s*\['extend edges', docBool\('depthOfField\.extendEdges', \{ doc: 'depthOfField\.extendEdges' \}\)\]/);
});

test('depthOfField.useDepth and flatDepthMm have rig panel rows after enabled, tooltips, and control entries', () => {
  const controls = JSON.parse(readFileSync(join(ROOT, 'host/web/docs/controls.json'), 'utf8'));
  assert.deepEqual(controls['depthOfField.useDepth'], { label: 'use depth', kind: 'switch', scope: 'main', pane: 'pane-rig', group: 'depthOfField' });
  assert.equal(controls['depthOfField.flatDepthMm'].label, 'flat depth (mm)');
  assert.ok(tip('depthOfField.useDepth'), 'the tooltip of useDepth');
  assert.ok(tip('depthOfField.flatDepthMm'), 'the tooltip of flatDepthMm');
  const panel = readFileSync(join(ROOT, 'host/web/panes/rigPanel.js'), 'utf8');
  assert.match(panel, /\['enabled', docBool\('depthOfField\.enabled'[^\n]*\n\s*\['use depth', docBool\('depthOfField\.useDepth', \{ doc: 'depthOfField\.useDepth' \}\)\],\n\s*\['flat depth \(mm\)', num\('depthOfField\.flatDepthMm',/);
});
