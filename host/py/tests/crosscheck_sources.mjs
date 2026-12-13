// Runs core/sources.js on a JSON case read from stdin and prints the result as JSON.
// The case is {kind, rig, image} for luminance, {kind, rig, positions, colors, cameraToWorld} for positions, or {kind: 'scale', rig} for the pinhole the page passes to the sidecar.
// The scale case prints {imageScale, efl, eflX}: imageScale of the normalized rig at its sources.assumedDistanceMm and the paraxial focal lengths at AUTO_FOCUS_LAMBDA_NM, as host/web/panes/sourcesDetection.js sends them.
// Images are {width, height, data} with interleaved channels.

import { pathToFileURL } from 'node:url';
import path from 'node:path';

const repoRoot = process.argv[2];
const load = (file) => import(pathToFileURL(path.join(repoRoot, 'core', file)).href);
const sources = await load('sources.js');

let input = '';
for await (const chunk of process.stdin) input += chunk;
const job = JSON.parse(input);
const image = (img) => ({ width: img.width, height: img.height, data: Float32Array.from(img.data) });

let result;
if (job.kind === 'scale') {
  const { normalizeRig, AUTO_FOCUS_LAMBDA_NM } = await load('rig.js');
  const { paraxialTrace } = await load('sensor.js');
  const rig = normalizeRig(job.rig);
  const para = paraxialTrace(rig.lens, AUTO_FOCUS_LAMBDA_NM);
  result = { imageScale: sources.imageScale(rig, rig.sources.assumedDistanceMm), efl: para.efl, eflX: para.eflX };
} else if (job.kind === 'luminance') {
  result = sources.emittersFromLuminance(image(job.image), job.rig);
} else {
  result = sources.emittersFromPositions(image(job.positions), image(job.colors), job.cameraToWorld, job.rig);
}
process.stdout.write(JSON.stringify(result));
