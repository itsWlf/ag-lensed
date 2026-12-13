// Runs core/conditionpresets.js on a JSON job read from stdin and writes the results to stdout, for test_condition_parity.py.
// Usage: node condition_parity.mjs REPO_ROOT < job.json
// The module source is loaded with its private unit and round exported, so the test can compare them too.
import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
import path from 'node:path';

const repoRoot = process.argv[2];
const coreDir = path.join(repoRoot, 'core');
const source = readFileSync(path.join(coreDir, 'conditionpresets.js'), 'utf8');
const glassUrl = pathToFileURL(path.join(coreDir, 'glass.js')).href;
const patched = source.replace("from './glass.js'", `from '${glassUrl}'`) + '\nexport { unit as __unit, round as __round };\n';
const cp = await import(`data:text/javascript;base64,${Buffer.from(patched).toString('base64')}`);

const chunks = [];
for await (const chunk of process.stdin) chunks.push(chunk);
const job = JSON.parse(Buffer.concat(chunks).toString('utf8'));

// Sets or deletes the value at a key path of a document.
function edit(doc, keys, value, remove) {
  let obj = doc;
  for (const key of keys.slice(0, -1)) obj = obj[key];
  const last = keys[keys.length - 1];
  if (remove) delete obj[last];
  else obj[last] = value;
}

// Runs the steps of a case on a copy of its document and returns each step's result and the final document.
function run(c) {
  const doc = structuredClone(job.docs[c.doc]);
  const results = [];
  for (const [op, ...args] of c.steps) {
    try {
      if (op === 'set') edit(doc, args[0], args[1], false);
      else if (op === 'delete') edit(doc, args[0], undefined, true);
      else if (op === 'applyBuild') results.push(cp.applyBuild(doc, args[0], args[1]) ?? null);
      else if (op === 'buildOf') results.push(cp.buildOf(doc, args[0]));
      else if (op === 'applyWear') results.push(cp.applyWear(doc, args[0], args[1]) ?? null);
      else if (op === 'wearOf') results.push(cp.wearOf(doc, args[0]));
      else if (op === 'conditionSeed') results.push(cp.conditionSeed(doc));
      else if (op === 'reseedCondition') results.push(cp.reseedCondition(doc, args[0]) ?? null);
      else throw new Error(`unknown step ${op}`);
    } catch (err) {
      return { error: err.constructor.name, results, doc };
    }
  }
  return { results, doc };
}

const out = {
  constants: {
    FIGURE_LAMBDA_NM: cp.FIGURE_LAMBDA_NM,
    FIGURE_PV_OVER_RMS: cp.FIGURE_PV_OVER_RMS,
    FIGURE_SPREAD: cp.FIGURE_SPREAD,
    FIGURE_CELL_PER_SEMI_DIAMETER: cp.FIGURE_CELL_PER_SEMI_DIAMETER,
    FIGURE_MIN_CELL_MM: cp.FIGURE_MIN_CELL_MM,
    BUILD_PRESETS: cp.BUILD_PRESETS,
    WEAR_FIELDS: cp.WEAR_FIELDS,
    WEAR_PRESETS: cp.WEAR_PRESETS,
    WEAR_SEED_OFFSETS: cp.WEAR_SEED_OFFSETS,
    CONDITION_SEED_MAX: cp.CONDITION_SEED_MAX,
  },
  unit: job.unit.map(([seed, salt]) => cp.__unit(seed, salt)),
  round: job.round.map(([v, digits]) => cp.__round(v, digits)),
  cases: job.cases.map(run),
};
process.stdout.write(JSON.stringify(out));
