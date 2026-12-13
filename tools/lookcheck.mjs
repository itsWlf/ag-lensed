#!/usr/bin/env node
// Renders a fixed set of lenses and scenes with the browser engine (tools/screenshots.mjs) and compares each frame with its reference in tests/look/.
// Usage: node tools/lookcheck.mjs [--update] [--out <folder>] [--only <text>]
// A frame passes when its picture, its layer energies, and its ghost counts are within the tolerances below; a failing frame gets a difference picture in the output folder.
// --update renders the set and writes it to tests/look/ as the new reference.
// --out keeps the renders and difference pictures in that folder; without it they go to a temporary folder that is removed after a pass.
// --only renders and compares only the frames whose file name contains the text.

import { spawnSync } from 'node:child_process';
import { readFile, writeFile, mkdir, rm, copyFile, readdir } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { pathToFileURL } from 'node:url';

import { ROOT } from './parity.mjs';
import { decodePng, encodePng } from './png.mjs';

const REF = join(ROOT, 'tests', 'look');
const WIDTH = 480;
const HEIGHT = 320;

// The frames of the check: each run is the cross product of its lenses, scenes, and variants (tools/screenshots.mjs names).
export const RUNS = [
  { lenses: ['dgauss.50mm', 'masterprime-2004.50mm', 'speedpanchro-1931.50mm', 'fisheye-nikkor-1970.6mm', 'cooke-anamorphic-zoom-2013.40mm'], scenes: ['axis', 'mid', 'edge', 'outside'], variants: ['on'] },
  { lenses: ['dgauss.50mm', 'summicron-1976.50mm'], scenes: ['axis', 'edge'], variants: ['off'] },
];

// Tolerances: mean absolute difference of the display picture in 8 bit steps, the fraction of pixels differing by more than PIXEL_STEP in any channel, the relative difference of each layer energy above ENERGY_FLOOR, and the relative difference of the count of ghosts drawn.
export const TOLERANCE = { meanStep: 0.1, pixelStep: 8, pixelFraction: 0.0005, energy: 0.01, energyFloor: 1e-6, ghosts: 0.02 };

function arg(name) {
  const i = process.argv.indexOf(name);
  return i > 0 ? process.argv[i + 1] : null;
}

// Renders every run into `out` and returns the rows of the results, each with its file name.
function render(out, only) {
  const rows = [];
  for (const [i, run] of RUNS.entries()) {
    const results = join(out, `results-${i}.json`);
    const lenses = only ? run.lenses.filter((l) => run.scenes.some((s) => run.variants.some((v) => `${l}__${s}__${v}.png`.includes(only)))) : run.lenses;
    if (!lenses.length) continue;
    const r = spawnSync(process.execPath, [join(ROOT, 'tools', 'screenshots.mjs'), '--out', out, '--lenses', lenses.join(','), '--scenes', run.scenes.join(','), '--variants', run.variants.join(','), '--width', String(WIDTH), '--height', String(HEIGHT), '--results', results], { stdio: ['ignore', 'inherit', 'inherit'] });
    if (r.status !== 0) throw new Error(`tools/screenshots.mjs failed on run ${i} (exit ${r.status})`);
  }
  return rows;
}

async function readRows(out) {
  const rows = {};
  for (const name of await readdir(out)) {
    if (!/^results-\d+\.json$/.test(name)) continue;
    const json = JSON.parse(await readFile(join(out, name), 'utf8'));
    for (const lens of json.results) for (const row of lens.rows) rows[row.file] = { ghostPaths: row.ghostPaths, ghostsDrawn: row.ghostsDrawn, energy: row.energy, error: row.error };
  }
  return rows;
}

// Compares two decoded pictures and returns { mean, fraction, diff }, diff being an RGBA difference picture amplified four times.
function comparePictures(a, b) {
  if (a.width !== b.width || a.height !== b.height) return { mean: Infinity, fraction: 1, diff: null };
  const n = a.width * a.height;
  const diff = new Uint8Array(n * 4);
  let sum = 0;
  let over = 0;
  for (let p = 0; p < n; p++) {
    let worst = 0;
    for (let k = 0; k < 3; k++) {
      const d = Math.abs(a.data[p * 4 + k] - b.data[p * 4 + k]);
      sum += d;
      worst = Math.max(worst, d);
      diff[p * 4 + k] = Math.min(255, d * 4);
    }
    diff[p * 4 + 3] = 255;
    if (worst > TOLERANCE.pixelStep) over++;
  }
  return { mean: sum / (n * 3), fraction: over / n, diff };
}

function compareRow(ref, got) {
  const problems = [];
  if (!got) return ['not rendered'];
  if (got.error) return [`render error: ${got.error}`];
  if (ref.ghostPaths !== got.ghostPaths) problems.push(`ghost paths ${got.ghostPaths}, reference ${ref.ghostPaths}`);
  if (Math.abs(got.ghostsDrawn - ref.ghostsDrawn) > TOLERANCE.ghosts * Math.max(1, ref.ghostsDrawn)) problems.push(`ghosts drawn ${got.ghostsDrawn}, reference ${ref.ghostsDrawn}`);
  for (const [layer, want] of Object.entries(ref.energy || {})) {
    const have = got.energy?.[layer];
    if (want === null || have === null || want === undefined || have === undefined) {
      if (want !== have) problems.push(`${layer} energy ${have}, reference ${want}`);
      continue;
    }
    if (Math.abs(have - want) > Math.max(TOLERANCE.energy * Math.abs(want), TOLERANCE.energyFloor)) problems.push(`${layer} energy ${have.toPrecision(4)}, reference ${want.toPrecision(4)} (${(((have - want) / (Math.abs(want) || 1)) * 100).toFixed(1)}%)`);
  }
  return problems;
}

async function main() {
  const update = process.argv.includes('--update');
  const only = arg('--only');
  const keep = arg('--out');
  const out = keep || join(tmpdir(), `lensed-look-${process.pid}`);
  await mkdir(out, { recursive: true });
  render(out, only);
  const rows = await readRows(out);

  if (update) {
    await mkdir(REF, { recursive: true });
    const prior = existsSync(join(REF, 'reference.json')) ? JSON.parse(await readFile(join(REF, 'reference.json'), 'utf8')) : { width: WIDTH, height: HEIGHT, frames: {} };
    for (const [file, row] of Object.entries(rows)) {
      if (row.error) throw new Error(`${file}: ${row.error}; not written as a reference`);
      await copyFile(join(out, file), join(REF, file));
      prior.frames[file] = row;
    }
    prior.width = WIDTH;
    prior.height = HEIGHT;
    await writeFile(join(REF, 'reference.json'), JSON.stringify(prior, null, 1) + '\n');
    console.log(`wrote ${Object.keys(rows).length} reference frames to tests/look/`);
    if (!keep) await rm(out, { recursive: true, force: true });
    return;
  }

  const reference = JSON.parse(await readFile(join(REF, 'reference.json'), 'utf8'));
  let failed = 0;
  const lines = [];
  for (const [file, ref] of Object.entries(reference.frames)) {
    if (only && !file.includes(only)) continue;
    const problems = compareRow(ref, rows[file]);
    let pic = { mean: NaN, fraction: NaN };
    if (rows[file] && existsSync(join(out, file))) {
      pic = comparePictures(decodePng(await readFile(join(REF, file))), decodePng(await readFile(join(out, file))));
      if (pic.mean > TOLERANCE.meanStep || pic.fraction > TOLERANCE.pixelFraction) {
        problems.push(`picture differs: mean ${pic.mean.toFixed(2)} steps, ${(pic.fraction * 100).toFixed(2)}% of pixels over ${TOLERANCE.pixelStep}`);
        if (pic.diff) await writeFile(join(out, file.replace(/\.png$/, '__diff.png')), encodePng(reference.width, reference.height, pic.diff));
      }
    }
    if (problems.length) failed++;
    lines.push(`${problems.length ? 'FAIL' : 'ok  '} ${file}  mean ${Number.isFinite(pic.mean) ? pic.mean.toFixed(2) : '-'}${problems.length ? '\n       ' + problems.join('\n       ') : ''}`);
  }
  console.log(lines.join('\n'));
  if (failed) {
    console.log(`FAIL: ${failed} of ${lines.length} frames differ from tests/look/. Renders and difference pictures are in ${out}. If the change is intended, run node tools/lookcheck.mjs --update.`);
    process.exitCode = 1;
  } else {
    console.log(`PASS: ${lines.length} frames match tests/look/`);
    if (!keep) await rm(out, { recursive: true, force: true });
  }
}

const isMain = process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url;
if (isMain) main().catch((err) => { console.error(err); process.exitCode = 1; });
