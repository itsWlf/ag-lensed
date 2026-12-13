// The Web version note (host/web/webNote.js): which lines each environment lists, the label in index.html, and the same lines in docs/APP.md.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

import { webVersionGaps, BROWSER_GAPS, SIDECAR_GAPS, SERVER_GAPS } from '../host/web/webNote.js';
import { docProblems } from '../host/web/docs/index.js';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');

test('the desktop shell lists nothing', () => {
  assert.deepEqual(webVersionGaps({ native: true, server: true, sidecar: true }), []);
});

test('static files list every line', () => {
  assert.deepEqual(webVersionGaps({ server: false, sidecar: false }), [...BROWSER_GAPS, ...SIDECAR_GAPS, ...SERVER_GAPS]);
});

test('serve.py with its sidecar lists only what a browser page leaves out', () => {
  assert.deepEqual(webVersionGaps({ server: true, sidecar: true }), BROWSER_GAPS);
  assert.deepEqual(webVersionGaps({ server: true, sidecar: false }), [...BROWSER_GAPS, ...SIDECAR_GAPS]);
});

test('every line follows the text rules', () => {
  const problems = [...BROWSER_GAPS, ...SIDECAR_GAPS, ...SERVER_GAPS].flatMap((line, i) => docProblems(`line ${i}`, line));
  assert.deepEqual(problems, []);
});

test('index.html has the hidden label beside the indicators', () => {
  const html = readFileSync(join(ROOT, 'index.html'), 'utf8');
  assert.match(html, /<button class="btn flat web-note hidden" type="button" id="web-note" data-doc="top\.webNote">Web version<\/button>\n\s*<span class="indicator" id="ind-sidecar"/);
});

test('docs/APP.md lists the same lines', () => {
  const doc = readFileSync(join(ROOT, 'docs/APP.md'), 'utf8');
  for (const line of [...BROWSER_GAPS, ...SIDECAR_GAPS, ...SERVER_GAPS]) assert.ok(doc.includes(line.replace(/\.$/, '')), line);
});
