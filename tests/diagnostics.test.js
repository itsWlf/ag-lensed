// The diagnostics of Help > Copy diagnostics and Help > Report a problem (host/web/io/diagnostics.js): path reduction, the text, the issue link, and the issue form they fill (.github/ISSUE_TEMPLATE/bug_report.yml).

import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { reducePaths, formatDiagnostics, issueUrl, lineValue, ISSUE_URL, URL_LIMIT, SHORTENED } from '../host/web/io/diagnostics.js';

const ROOT = join(fileURLToPath(import.meta.url), '..', '..');

test('Windows paths reduce to file names', () => {
  assert.equal(reducePaths('Cannot read C:\\' + 'Users\\jane\\shots\\plate.0001.exr: denied'), 'Cannot read plate.0001.exr: denied');
  assert.equal(reducePaths('cannot open D:/Shots/x/lens.json.'), 'cannot open lens.json.');
  assert.equal(reducePaths('(C:\\' + 'Users\\Jane Doe\\Desktop\\a b\\scene.lensedscene.json)'), '(scene.lensedscene.json)');
  assert.equal(reducePaths('at \\\\server\\share\\jane\\b.exr, then'), 'at b.exr, then');
  assert.equal(reducePaths('home C:\\' + 'Users\\jane'), 'home ~');
});

test('POSIX paths reduce to file names', () => {
  assert.equal(reducePaths('open /' + 'home/jane/shots/a.exr failed'), 'open a.exr failed');
  assert.equal(reducePaths('"/' + 'Users/Jane Doe/Movies/take.exr"'), '"take.exr"');
  assert.equal(reducePaths('~/Library/Logs/com.lensed.app/lensed.log'), 'lensed.log');
  assert.equal(reducePaths('home is /' + 'Users/jane'), 'home is ~');
});

test('folder names with spaces, brackets, commas, and quotes reduce whole', () => {
  assert.equal(reducePaths('no file D:/Clients/Acme Secret Project/shot 010/plate.exr: denied'), 'no file plate.exr: denied');
  assert.equal(reducePaths('C:\\' + "Users\\Jane (Work)\\a, b's\\x.exr failed"), 'x.exr failed');
  assert.equal(reducePaths('at file:///' + 'home/jane/my shots/x.exr'), 'at file://x.exr');
  assert.equal(reducePaths('?path=C%3A%5C' + 'Users%5Cjane%5Cx.exr'), '?path=x.exr');
});

test('two paths, a URL after a path, and the next line stay apart', () => {
  assert.equal(reducePaths('from D:\\a b\\c.exr to E:\\d e\\f.exr'), 'from c.exr to f.exr');
  assert.equal(reducePaths('D:\\a\\c.exr, see https://github.com/a/b'), 'c.exr, see https://github.com/a/b');
  assert.equal(reducePaths('D:\\a\\c.exr\n1/2'), 'c.exr\n1/2');
});

test('text that is not a path stays', () => {
  for (const text of ['see https://github.com/sethgjosephson/lensed/issues', 'f/2 and 1/2', 'Canon 50mm f/1.4', 'ghosts 12/40', 'a/b']) assert.equal(reducePaths(text), text);
});

test('user names never survive', () => {
  const names = ['jane', 'Jane Doe'];
  const text = reducePaths('C:\\' + 'Users\\jane\\x.exr; lens by Jane Doe; JANE; user jane.', names);
  assert.doesNotMatch(text, /jane/i);
  assert.equal(text, 'x.exr; lens by <user>; <user>; user <user>.');
  // A home folder named with a space, ended by the end of the line, loses the part a path holds and the name the shell lists.
  assert.doesNotMatch(reducePaths('profile C:\\' + 'Users\\Jane Doe', names), /jane/i);
  assert.doesNotMatch(reducePaths('/' + 'home/jane', names), /jane/i);
});

const SHELL = {
  lines: [
    ['Lensed', '0.1.1 (release, git abc1234)'],
    ['OS', 'Windows 11 10.0.26100 (x86_64)'],
    ['GPU', 'NVIDIA GeForce RTX 4080'],
    ['Driver', 'NVIDIA 591.44'],
    ['Backend', 'Dx12'],
    ['Python helper', 'failed'],
    ['Python last error', 'FileNotFoundError: C:\\' + 'Users\\jane\\AppData\\Roaming\\lensed\\x.usd'],
  ],
  log: '[2026-12-15][10:00:00][app_lib::native][WARN] native viewport frame server: C:\\' + 'Users\\jane\\a.exr\n[2026-12-15][10:00:01][wgpu_hal][ERROR] device lost',
  lastRun: { unclean: true, note: 'Time: 2026-12-14 22:10:03 UTC\nPanic: index out of bounds\nLocation: render.rs:512' },
  names: ['jane'],
};
const PAGE = {
  viewport: 'native',
  nativeMessage: 'The native viewport failed (cannot read /' + 'home/jane/x.exr)',
  window: { width: 1800, height: 1100, scale: 1.5 },
  plate: { name: 'C:\\' + 'Users\\jane\\shots\\secret_shot_v003.0001.EXR', width: 4096, height: 2160 },
  lens: 'Double Gauss 50mm',
  sections: ['primary', 'ghosts', 'sensorResponse'],
};

test('the diagnostics text holds every line in order, with no paths and no plate name', () => {
  const text = formatDiagnostics(SHELL, PAGE);
  const names = text.split('\n').map((l) => l.split(':')[0]);
  assert.deepEqual(names.slice(0, 14), ['Lensed', 'OS', 'GPU', 'Driver', 'Backend', 'Viewport', 'Last native message', 'Window', 'Plate', 'Lens', 'Sections on', 'Python helper', 'Python last error', 'Last run']);
  assert.equal(lineValue(text, 'Plate'), '.exr, 4096 x 2160');
  assert.equal(lineValue(text, 'Window'), '1800 x 1100 at 1.5x');
  assert.equal(lineValue(text, 'Sections on'), '3 (primary, ghosts, sensorResponse)');
  assert.equal(lineValue(text, 'Last native message'), 'The native viewport failed (cannot read x.exr)');
  assert.equal(lineValue(text, 'Python last error'), 'FileNotFoundError: x.usd');
  assert.match(text, /Last run: closed unexpectedly\nCrash note:\n {2}Time: 2026-12-14 22:10:03 UTC\n {2}Panic: index out of bounds/);
  assert.match(text, /Log \(last 20 lines\):\n.*frame server: a\.exr\n.*device lost$/);
  assert.doesNotMatch(text, /jane|secret_shot|Users|\\/i);
});

test('the web version formats the page part alone', () => {
  const text = formatDiagnostics(null, { viewport: 'WebGPU', webgpuAdapter: 'nvidia ada', plate: null, lens: '', sections: [] });
  assert.equal(text, 'Lensed: web version\nViewport: WebGPU\nWebGPU adapter: nvidia ada\nPlate: none\nLens: untitled\nSections on: 0');
});

test('the issue link fills the form fields by id and encodes them', () => {
  const diagnostics = formatDiagnostics(SHELL, PAGE);
  const { url, shortened } = issueUrl({ diagnostics }, 100000);
  assert.equal(shortened, false);
  assert.ok(url.startsWith(`${ISSUE_URL}?template=bug_report.yml&`));
  const params = new URL(url).searchParams;
  assert.equal(params.get('where'), 'Desktop app');
  assert.equal(params.get('version'), '0.1.1 (release, git abc1234)');
  assert.equal(params.get('os'), 'Windows 11 10.0.26100 (x86_64)');
  assert.equal(params.get('gpu'), 'NVIDIA GeForce RTX 4080, driver NVIDIA 591.44, Dx12');
  assert.equal(params.get('diagnostics'), diagnostics);
  assert.equal(params.has('title'), false);
  assert.doesNotMatch(url, /[ \n#]/);
  assert.equal(new URL(issueUrl({ diagnostics, title: 'Lensed closed unexpectedly' }, 100000).url).searchParams.get('title'), 'Lensed closed unexpectedly');
});

test('a long diagnostics text is shortened by whole lines to fit the link', () => {
  const diagnostics = formatDiagnostics({ ...SHELL, log: Array.from({ length: 20 }, (_, i) => `[2026-12-15][10:00:${String(i).padStart(2, '0')}][wgpu_hal][WARN] a warning that takes some room, number ${i}`).join('\n') }, PAGE);
  const { url, shortened } = issueUrl({ diagnostics });
  assert.equal(shortened, true);
  assert.ok(url.length <= URL_LIMIT, `${url.length}`);
  const sent = new URL(url).searchParams.get('diagnostics');
  assert.ok(sent.endsWith(`\n${SHORTENED}`));
  const kept = sent.slice(0, -SHORTENED.length - 1);
  assert.ok(diagnostics.startsWith(`${kept}\n`), 'the shortened text is whole lines from the start');
  assert.ok(kept.startsWith('Lensed: 0.1.1'));
  // Characters that encode to several bytes are counted as sent.
  const wide = issueUrl({ diagnostics: `Lensed: 1\n${'\u00e9'.repeat(3000)}` });
  assert.ok(wide.url.length <= URL_LIMIT && wide.shortened);
  // A limit below the fields alone leaves the diagnostics out.
  assert.equal(new URL(issueUrl({ diagnostics }, 200).url).searchParams.has('diagnostics'), false);
});

test('the issue form has the fields the link fills', () => {
  const form = readFileSync(join(ROOT, '.github/ISSUE_TEMPLATE/bug_report.yml'), 'utf8');
  const ids = [...form.matchAll(/^ {4}id: (\S+)$/gm)].map((m) => m[1]);
  assert.deepEqual(ids, ['what_happened', 'steps', 'expected', 'where', 'version', 'os', 'gpu', 'diagnostics']);
  for (const where of ['Desktop app', 'OpenFX in Resolve', 'OpenFX in Nuke', 'After Effects', 'Command line', 'Other']) assert.match(form, new RegExp(`^ {8}- ${where}$`, 'm'));
  assert.match(form, /render: text/);
  assert.match(form, /Paste from Help > Copy diagnostics\./);
  assert.match(readFileSync(join(ROOT, '.github/ISSUE_TEMPLATE/config.yml'), 'utf8'), /^blank_issues_enabled: true$/m);
});

test('the Help menu has the two items and the page listens for them', () => {
  const lib = readFileSync(join(ROOT, 'app/src-tauri/src/lib.rs'), 'utf8');
  assert.match(lib, /with_id\("report-problem", "Report a problem"\)/);
  assert.match(lib, /with_id\("copy-diagnostics", "Copy diagnostics"\)/);
  const report = readFileSync(join(ROOT, 'host/web/report.js'), 'utf8');
  assert.match(report, /onAction\('report-problem'/);
  assert.match(report, /onAction\('copy-diagnostics'/);
  const app = readFileSync(join(ROOT, 'docs/APP.md'), 'utf8');
  assert.match(app, /\| Help \| Report a problem, Copy diagnostics, Open log folder, About \|/);
});
