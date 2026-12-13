#!/usr/bin/env node
// Times the calls of core/ that cross to the WebAssembly module against the same work done per call, and prints nanoseconds per call.
// Usage: node tools/shimbench.mjs [lens file from the repository root]
// Each line is the median of 7 runs.

import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { lensHandle, forgetLens, paraxialOf, traceRays, RAY_STRIDE } from '../core/handles.js';
import { normalizeRig } from '../core/rig.js';
import { paraxialTrace } from '../core/sensor.js';
import { traceRay } from '../core/trace.js';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const file = process.argv[2] || 'lenses/dgauss.50mm.json';
const lens = normalizeRig(JSON.parse(readFileSync(join(ROOT, file), 'utf8'))).lens;

// Nanoseconds per call of fn, which runs `calls` calls per run.
function time(label, calls, fn) {
  const runs = [];
  let sink = 0;
  for (let r = 0; r < 9; r++) {
    const t0 = process.hrtime.bigint();
    sink += fn();
    const ns = Number(process.hrtime.bigint() - t0) / calls;
    if (r >= 2) runs.push(ns);
  }
  runs.sort((a, b) => a - b);
  console.log(`${label.padEnd(58)} ${runs[3].toFixed(0).padStart(9)} ns`);
  return sink;
}

const sd = lens.surfaces[0].semiDiameter;
const N = 20000;
const rays = new Float64Array(N * RAY_STRIDE);
for (let i = 0; i < N; i++) {
  const a = (i * 0.61803398875) % 1;
  const b = (i * 0.75487766625) % 1;
  rays.set([(a - 0.5) * sd, (b - 0.5) * sd, -2 * sd, 0.05 * (a - 0.5), 0.05 * (b - 0.5), 1, 550], i * RAY_STRIDE);
}
const path = { reflectAt: [4, 1] };

console.log(`${file}, ${lens.surfaces.length} surfaces`);
time('paraxialTrace', 20000, () => { let s = 0; for (let i = 0; i < 20000; i++) s += paraxialTrace(lens, 550).efl; return s; });
time('paraxialOf (handle)', 20000, () => { let s = 0; for (let i = 0; i < 20000; i++) s += paraxialOf(lens, 550).efl; return s; });
for (const [name, p] of [['direct', null], ['ghost 4-1', path]]) {
  time(`traceRay, ${name}, per ray`, N, () => {
    let s = 0;
    for (let i = 0; i < N; i++) {
      const o = i * RAY_STRIDE;
      s += traceRay(lens, [rays[o], rays[o + 1], rays[o + 2]], [rays[o + 3], rays[o + 4], rays[o + 5]], 550, p).throughput;
    }
    return s;
  });
  time(`traceRays (handle, one batch), ${name}, per ray`, N, () => traceRays(lens, rays, p)[7]);
  time(`traceRays (handle, one ray per call), ${name}, per ray`, N, () => {
    let s = 0;
    for (let i = 0; i < N; i++) s += traceRays(lens, rays.subarray(i * RAY_STRIDE, (i + 1) * RAY_STRIDE), p)[7];
    return s;
  });
}
time('lensHandle, made new', 200, () => { for (let i = 0; i < 200; i++) { forgetLens(lens); lensHandle(lens); } return 0; });
