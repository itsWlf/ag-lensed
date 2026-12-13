#!/usr/bin/env node
// Runs the test batteries of the repository that this machine can run and prints one table of the results.
// Usage: node tools/check.mjs [--quick] [--changed [ref]] [--only a,b] [--skip a,b] [--serial] [--logs <folder>]
// --quick runs the fast checks the pre-commit hook runs (tools/hooks/pre-commit).
// --changed runs the quick checks and the batteries whose files changed against ref (default: the merge base with origin/main, else main), including uncommitted and untracked files.
// --only and --skip take battery names from the table below.
// The batteries that use the GPU (the browser ones, rust, and shell) run one after another in one lane, and the others in a second lane at the same time; --serial runs every battery in one lane.
// Each battery's output goes to <logs>/<name>.log (a temporary folder by default), and the table names the log of every failure.
// A battery whose program is missing (cargo, uv) is skipped and reported as skipped, not passed.
// Every tools/*.battery.mjs file adds batteries: its FIRST list runs before the batteries below and its LAST list after them.
// Exits 1 when any battery fails.

import { spawn, spawnSync } from 'node:child_process';
import { mkdirSync, createWriteStream, existsSync, readdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { pathToFileURL } from 'node:url';

import { ROOT } from './parity.mjs';

const NODE = process.execPath;
const MINUTE = 60000;

// Files whose change can affect every battery.
const SHARED = /^tools\/(check|parity)\.mjs$/;
const PHYSICS = /^(core|kernels|lenses)\/|^host\/web\/gpu\//;

// The batteries in the order they run: name, what it guards, command, working folder, time limit, whether --quick runs it, whether it uses the GPU, and the changed paths that select it for --changed (quick batteries always run).
// `prepare` runs before the command, and the battery fails when it throws; `needs` names a program that must be on PATH; `optional` names a file the battery needs in this checkout.
export const BATTERIES = [
  { name: 'docs', does: 'doc text rules, plugin parameter tables, and the built WebAssembly module', cmd: [NODE, '--test', 'tests/docs.test.js', 'tests/nukepanel.test.js', 'tests/wasm.test.js'], limit: 2 * MINUTE, quick: true },
  { name: 'node', does: 'Node tests of core/ and the host modules', cmd: [NODE, '--test', 'tests/'], limit: 15 * MINUTE, paths: [/^(core|kernels|host|tests|lenses|plugins)\//, /^tools\//] },
  { name: 'smoke', does: 'app page loads with no error', cmd: [NODE, 'tools/smoke.mjs'], limit: 5 * MINUTE, gpu: true, paths: [/^(core|kernels|host\/web)\//, /^index\.html$/, /^tools\/smoke\.mjs$/] },
  { name: 'doccheck', does: 'every control of the page has a doc line', cmd: [NODE, 'tools/doccheck.mjs'], limit: 5 * MINUTE, gpu: true, paths: [/^host\/web\//, /^index\.html$/, /^tools\/doccheck\.mjs$/] },
  { name: 'ui', does: 'UI flows: lens, source, sections, undo, panels, docs, playback', cmd: [NODE, 'tools/uicheck.mjs'], limit: 10 * MINUTE, gpu: true, optional: 'tools/uicheck.mjs', paths: [/^(core|kernels|host\/web)\//, /^index\.html$/, /^tools\/uicheck\.mjs$/] },
  { name: 'parity', does: 'GPU kernels agree with the CPU tracer', cmd: [NODE, 'tools/parity.mjs'], limit: 15 * MINUTE, gpu: true, paths: [/^(core|kernels)\//, /^host\/web\/gpu\//, /^tests\/parity/] },
  { name: 'look', does: 'renders match the references in tests/look/', cmd: [NODE, 'tools/lookcheck.mjs'], limit: 30 * MINUTE, gpu: true, paths: [PHYSICS, /^tests\/look\//, /^tools\/(lookcheck|screenshots|png)\.mjs$/] },
  { name: 'python', does: 'sidecar tests', cmd: ['uv', 'run', 'pytest', '-q'], cwd: 'host/py', limit: 15 * MINUTE, needs: 'uv', prepare: prepareRoutes, paths: [/^host\/py\//, /^serve\.py$/, /^core\//, /^README\.md$/, /^engine\/lensed-session\/(src\/api|examples)\//] },
  { name: 'rust', does: 'Rust engine, packing, native renderer, plugin C interface', cmd: ['cargo', 'test', '--release', '--', '--test-threads=1'], cwd: 'engine', limit: 40 * MINUTE, needs: 'cargo', gpu: true, paths: [/^engine\//, /^(core|kernels)\//, /^host\/web\/gpu\//, /^tests\/equiv\//, /^plugins\/(ofx|ae)\//] },
  { name: 'shell', does: 'desktop shell and its native render against the browser export', cmd: ['cargo', 'test', '--lib', '--test', 'native_equivalence', '--', '--test-threads=1'], cwd: 'app/src-tauri', limit: 40 * MINUTE, needs: 'cargo', gpu: true, prepare: prepareShell, paths: [/^app\//, /^engine\/lensed-(gpu|pack|core|session)\//, /^tests\/equiv\//] },
  { name: 'lint', does: 'clippy over the Rust crates and the TypeScript check of the files jsconfig.json names', cmd: [NODE, 'tools/lint.mjs'], limit: 30 * MINUTE, paths: [/^(engine|plugins\/ae|app\/src-tauri)\//, /^(core|host\/web\/io)\/[^/]+\.js$/, /^(jsconfig\.json|rustfmt\.toml|tools\/lint\.mjs)$/] },
];

// The shell's build needs app/dist and app/src-tauri/pyenv-stage, both ignored by git; app/scripts/ensure-dist.js makes the placeholders the tests need.
function prepareShell() {
  spawnSync(NODE, [join(ROOT, 'app', 'scripts', 'ensure-dist.js')], { stdio: 'ignore' });
}

// The sidecar tests compare serve.py's routes with the shell's Rust routes, which run in the routes example of lensed-session (host/py/tests/test_native_routes.py); without cargo those tests skip.
function prepareRoutes() {
  if (onPath('cargo')) spawnSync('cargo', ['build', '--release', '-p', 'lensed-session', '--example', 'routes'], { cwd: join(ROOT, 'engine'), stdio: 'ignore', shell: process.platform === 'win32' });
}

function arg(name) {
  const i = process.argv.indexOf(name);
  if (i < 0) return null;
  const next = process.argv[i + 1];
  return next && !next.startsWith('--') ? next : '';
}

function git(...args) {
  const r = spawnSync('git', args, { cwd: ROOT, encoding: 'utf8' });
  return r.status === 0 ? r.stdout.trim() : null;
}

// Returns the paths changed against ref, committed or not, and untracked files, with forward slashes.
export function changedFiles(ref) {
  const base = ref || git('merge-base', 'HEAD', 'origin/main') || git('merge-base', 'HEAD', 'main') || 'HEAD';
  const lists = [git('diff', '--name-only', base), git('ls-files', '--others', '--exclude-standard')];
  return [...new Set(lists.filter(Boolean).flatMap((l) => l.split('\n')).filter(Boolean))];
}

// Whether a battery is selected by a list of changed paths.
export function selectedBy(battery, files) {
  if (battery.quick) return true;
  return files.some((f) => SHARED.test(f) || (battery.paths || []).some((re) => re.test(f)));
}

function onPath(program) {
  const r = spawnSync(program, ['--version'], { stdio: 'ignore', shell: process.platform === 'win32' });
  return r.status === 0;
}

// Stops a battery and every process it started: on Windows child.kill() ends only the shell or cargo, and the test programs under it keep running.
function killTree(child) {
  if (process.platform === 'win32') spawnSync('taskkill', ['/pid', String(child.pid), '/T', '/F'], { stdio: 'ignore' });
  else child.kill();
}

// Runs one battery with its output in `logFile`; resolves to { status, ms }, status being 'pass', 'fail', or 'timeout'.
function run(battery, logFile) {
  return new Promise((resolve) => {
    const log = createWriteStream(logFile);
    const start = Date.now();
    const [cmd, ...args] = battery.cmd;
    const child = spawn(cmd, args, { cwd: join(ROOT, battery.cwd || '.'), shell: process.platform === 'win32' && cmd !== NODE });
    child.stdout.pipe(log, { end: false });
    child.stderr.pipe(log, { end: false });
    let timedOut = false;
    const timer = setTimeout(() => {
      timedOut = true;
      killTree(child);
    }, battery.limit);
    child.on('close', (code) => {
      clearTimeout(timer);
      log.end();
      resolve({ status: timedOut ? 'timeout' : code === 0 ? 'pass' : 'fail', ms: Date.now() - start });
    });
    child.on('error', (err) => {
      clearTimeout(timer);
      log.end(String(err));
      resolve({ status: 'fail', ms: Date.now() - start });
    });
  });
}

// Returns the batteries with those of every tools/*.battery.mjs file added.
async function allBatteries() {
  const first = [];
  const last = [];
  for (const name of readdirSync(join(ROOT, 'tools')).filter((n) => n.endsWith('.battery.mjs')).sort()) {
    const mod = await import(pathToFileURL(join(ROOT, 'tools', name)).href);
    first.push(...(mod.FIRST || []));
    last.push(...(mod.LAST || []));
  }
  return [...first, ...BATTERIES, ...last];
}

async function main() {
  const quick = process.argv.includes('--quick');
  const changedArg = arg('--changed');
  const only = arg('--only')?.split(',');
  const skip = arg('--skip')?.split(',') || [];
  const serial = process.argv.includes('--serial');
  const logs = arg('--logs') || join(tmpdir(), `lensed-check-${process.pid}`);
  mkdirSync(logs, { recursive: true });
  const files = changedArg !== null ? changedFiles(changedArg) : null;
  if (files) console.log(`${files.length} changed files`);
  const chosen = (await allBatteries()).filter((b) => {
    if (skip.includes(b.name)) return false;
    if (only) return only.includes(b.name);
    if (quick) return !!b.quick;
    if (files) return selectedBy(b, files);
    return true;
  });

  const rows = new Map();
  const runnable = [];
  for (const b of chosen) {
    if (b.optional && !existsSync(join(ROOT, b.optional))) rows.set(b.name, [b.name, 'skip', 0, `${b.optional} is not in this checkout`]);
    else if (b.needs && !onPath(b.needs)) rows.set(b.name, [b.name, 'skip', 0, `${b.needs} is not on PATH`]);
    else {
      rows.set(b.name, null);
      runnable.push(b);
    }
  }

  const runLane = async (lane) => {
    for (const b of lane) {
      const logFile = join(logs, `${b.name}.log`);
      let prepared = true;
      try {
        b.prepare?.();
      } catch (err) {
        prepared = false;
        writeFileSync(logFile, `${err.message}\n`);
      }
      const { status, ms } = prepared ? await run(b, logFile) : { status: 'fail', ms: 0 };
      if (!quick) console.log(`${status.padEnd(7)} ${b.name} (${(ms / 1000).toFixed(0)} s): ${b.does}`);
      rows.set(b.name, [b.name, status, ms, status === 'pass' ? '' : logFile]);
    }
  };
  // The quick batteries run first and alone, so a broken basic check reports before the long ones start.
  const first = runnable.filter((b) => b.quick);
  const rest = runnable.filter((b) => !b.quick);
  const start = Date.now();
  await runLane(first);
  if (serial) await runLane(rest);
  else await Promise.all([runLane(rest.filter((b) => b.gpu)), runLane(rest.filter((b) => !b.gpu))]);

  const table = [...rows.values()];
  const failed = table.filter((r) => r[1] === 'fail' || r[1] === 'timeout');
  console.log('');
  for (const [name, status, ms, note] of table) console.log(`${status.padEnd(7)} ${name.padEnd(9)} ${(ms / 1000).toFixed(0).padStart(5)} s  ${note}`);
  const skipped = table.filter((r) => r[1] === 'skip').length;
  const total = `${((Date.now() - start) / 1000).toFixed(0)} s in all`;
  console.log(failed.length ? `FAIL: ${failed.map((r) => r[0]).join(', ')} (${total})` : `PASS: ${table.length - skipped} batteries${skipped ? `, ${skipped} skipped` : ''} (${total})`);
  process.exitCode = failed.length ? 1 : 0;
}

const isMain = process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url;
if (isMain) main().catch((err) => { console.error(err); process.exitCode = 1; });
