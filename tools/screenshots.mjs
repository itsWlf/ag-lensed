#!/usr/bin/env node
// Renders one frame per lens, scene, and variant with the browser engine and writes the viewport's picture of it as PNG, with an INDEX.md of frame times, ghost counts, and layer energies.
// Usage: node tools/screenshots.mjs --out <folder> [--lenses a,b] [--scenes axis,mid,edge,outside,startup] [--variants off,on] [--width 1920] [--height 1280] [--exposure stops] [--barrel <json>] [--patch <json>] [--source-deg r] [--results <file.json>]
// --source-deg sets the angular radius in degrees of the source of the axis, mid, edge, and outside scenes (0.3 by default); the index records it.
// --patch merges a JSON object into each frame's rig one level deep (for example {"ghosts": {"cellPixels": 0}}), in every variant; the index records it.
// --barrel sets lens.barrel of every frame to the JSON object given (for example {"enabled": true, "clearanceMm": 0.25, "wavinessRad": 0.004}), in every variant, and drops the rig's own lens.walls so the barrel's walls are drawn; the index records it.
// --exposure adds that many stops to each rig's render.exposure for the composite, to show faint layers; the index records it.
// With --results, the per frame results are kept in that file; a later run with the same file keeps the frames already written and draws only the missing and failed ones, and the index covers both.
// Uses the static server, headless browser, and DevTools client of tools/parity.mjs.
// Each frame is drawn at the real quality (real_rig of engine/lensed-pack/src/draft.rs) with the rig's own sections, and composited to a canvas of --width by --height through fsDisplay at render.exposure with the viewport's default highlight rolloff, sRGB encoded, as the viewport shows it.
// The canvas is read with toDataURL, so the PNG is the display encoded frame, letterboxed as the viewport fits a sensor of another aspect.
// Files are named <lens>__<scene>__<variant>.png.
// Scenes: one white source of radiance 300 and angular radius 0.3 degrees on black, at (0, 0) degrees (axis), at (12, 5) degrees (mid), at the paraxial field edge 2 percent inside the frame corner (edge), 1.5 degrees past the paraxial frame edge on the long axis (outside), and the manual emitter of project/startup.lensedscene.json (startup).
// Variants: off is the rig as saved; on adds iris.faceReflectance 0.05, lens.barrel at clearanceMm 0.25, lens.edgeFinish anodized with edgeScatter.maxSamples 65536, and a sensor.stack of two coated N-BK7 plates.
// Layer energies are each layer's sum times its pixel area in mm^2 (the flux units of the ghost meshes), as Rec. 709 luminance; the scatter is renderer.stats.edgeScatter.accounting.inFrame, and the glare column is the glare layer less that scatter, since the scatter draws into the glare layer.
// Frames run one at a time; a frame that loses the device or does not finish within FRAME_TIMEOUT_MS is recorded as lost and the browser is started again for the next frame.

import { writeFile, mkdir, readFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

import { ROOT, findBrowser, sleep, startStaticServer, sweepOrphans, launchBrowser, openTab, CdpClient } from './parity.mjs';

const FRAME_TIMEOUT_MS = 20 * 60 * 1000;
const INIT_TIMEOUT_MS = 120000;

// Lenses: name for the files, and the rig file under lenses/ or the scene whose inline rig is used.
export const LENSES = [
  { name: 'dgauss.50mm', rig: 'lenses/dgauss.50mm.json' },
  { name: 'masterprime-2004.50mm', rig: 'lenses/masterprime-2004.50mm.json' },
  { name: 'signature-solved.47mm', rig: 'lenses/signature-solved.47mm.json' },
  { name: 'cooke-anamorphic-zoom-2013.40mm', rig: 'lenses/cooke-anamorphic-zoom-2013.40mm.json' },
  { name: 'sirui-2019.35mm', rig: 'lenses/sirui-2019.35mm.json' },
  { name: 'superspeed-1975.35mm', rig: 'lenses/superspeed-1975.35mm.json' },
  { name: 'planar-1973.85mm', rig: 'lenses/planar-1973.85mm.json' },
  { name: 'speedpanchro-1931.50mm', rig: 'lenses/speedpanchro-1931.50mm.json' },
  { name: 'summicron-1976.50mm', rig: 'lenses/summicron-1976.50mm.json' },
  { name: 'hologon-1967.15mm', rig: 'lenses/hologon-1967.15mm.json' },
  { name: 'fisheye-nikkor-1970.6mm', rig: 'lenses/fisheye-nikkor-1970.6mm.json' },
  { name: 'nikon-e-tele-1979.135mm', rig: 'lenses/nikon-e-tele-1979.135mm.json' },
  { name: 'zoom-nikkor-1981.80mm', rig: 'lenses/zoom-nikkor-1981.80mm.json' },
  { name: 'cooke-anamorphic-sf.32mm', rig: 'lenses/lookalike/cooke-anamorphic-i-special-flare/cooke-anamorphic-i-special-flare.32mm.json' },
];

export const SCENES = ['axis', 'mid', 'edge', 'outside', 'startup'];
export const VARIANTS = ['off', 'on'];

// The source of the axis, mid, edge, and outside scenes.
const SOURCE_RADIANCE = 300;
let SOURCE_RADIUS_DEG = 0.3;
const MID_DEG = [12, 5];
// Fraction of the frame corner at which the edge source's paraxial image lies.
const EDGE_FRACTION = 0.98;
// Degrees past the paraxial frame edge of the outside source, on the long axis.
const OUTSIDE_PAST_DEG = 1.5;

// What the on variant adds.
export const ON_SETTINGS = {
  faceReflectance: 0.05,
  barrelClearanceMm: 0.25,
  edgeFinish: 'anodized',
  maxSamples: 65536,
  // The two plate stack of the part 4 task A3 measurement (docs/schema/sensor.md, sensor.stack).
  stack: [
    { thicknessMm: 1.45, glass: 'N-BK7', coating: { type: 'preset', name: 'broadband-modern' }, gapMm: 0.5, semiDiameterMm: null },
    { thicknessMm: 0.8, glass: 'N-BK7', coating: { type: 'preset', name: 'broadband-modern' }, gapMm: 0.5, semiDiameterMm: null },
  ],
};

// A rig document with each section of `patch` merged into it one level deep.
function patched(doc, patch) {
  const out = { ...doc };
  for (const [k, v] of Object.entries(patch)) out[k] = v && typeof v === 'object' && !Array.isArray(v) ? { ...(doc[k] || {}), ...v } : v;
  return out;
}

// A lens without its own wall list, so lens.barrel derives the walls.
function withoutWalls(lens) {
  const out = { ...lens };
  delete out.walls;
  return out;
}

function parseArgs(argv) {
  const args = { out: null, lenses: null, scenes: SCENES, variants: VARIANTS, width: 1920, height: 1280, exposure: 0, barrel: null, patch: null, sourceDeg: null, results: null };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    const next = () => argv[++i];
    if (a === '--out') args.out = resolve(next());
    else if (a === '--lenses') args.lenses = next().split(',');
    else if (a === '--scenes') args.scenes = next().split(',');
    else if (a === '--variants') args.variants = next().split(',');
    else if (a === '--width') args.width = Number(next());
    else if (a === '--height') args.height = Number(next());
    else if (a === '--exposure') args.exposure = Number(next());
    else if (a === '--barrel') args.barrel = JSON.parse(next());
    else if (a === '--patch') args.patch = JSON.parse(next());
    else if (a === '--source-deg') args.sourceDeg = Number(next());
    else if (a === '--results') args.results = resolve(next());
    else throw new Error(`unknown argument ${a}`);
  }
  if (!args.out) throw new Error('--out <folder> is required');
  if (args.sourceDeg) SOURCE_RADIUS_DEG = args.sourceDeg;
  return args;
}

// The page side: imports the engine, keeps one device and renderer, and draws a frame on request.
// It runs in the page as the source of this function, so it imports by URL and reads nothing from this module.
function pageMain(width, height) {
  window.shots = (async () => {
    // The modules of core/ call the Rust core, so the WebAssembly module is installed first.
    await (await import(location.origin + '/host/web/wasmLoader.js')).loadWasm();
    const { normalizeRig, AUTO_FOCUS_LAMBDA_NM } = await import(location.origin + '/core/rig.js');
    const { paraxialTrace } = await import(location.origin + '/core/sensor.js');
    const { REC709_LUMA } = await import(location.origin + '/core/color.js');
    const { createRenderer, requestRendererDevice } = await import(location.origin + '/host/web/gpu/renderer.js');
    const canvas = document.createElement('canvas');
    canvas.width = width;
    canvas.height = height;
    document.body.append(canvas);
    const device = await requestRendererDevice();
    const state = { lost: null };
    device.lost.then((info) => { state.lost = info.message || info.reason || 'lost'; });
    const renderer = createRenderer(device, canvas.getContext('webgpu'));
    await renderer.ready;
    renderer.setDisplay('rolloff');
    renderer.setDraft({ quality: 'real' });

    // Field angles of the scene sources from the normalized rig: tangents of the x and y angles.
    function geometry(rigDoc) {
      const n = normalizeRig(rigDoc);
      const para = paraxialTrace(n.lens, AUTO_FOCUS_LAMBDA_NM);
      const efl = Math.abs(para.efl);
      const eflX = Math.abs(Number.isFinite(para.eflX) ? para.eflX : para.efl);
      return { efl, eflX, width: n.sensor.width, height: n.sensor.height, cols: n.sensor.cols, rows: n.sensor.rows };
    }

    function luminance(rgb) {
      return REC709_LUMA[0] * rgb[0] + REC709_LUMA[1] * rgb[1] + REC709_LUMA[2] * rgb[2];
    }

    // Luminance sum of a packed float32 RGB layer times its pixel area, in mm^2 of the sensor.
    function layerEnergy(layer, sensorW, sensorH) {
      const f = new Float32Array(layer.data.buffer, layer.data.byteOffset, layer.width * layer.height * 3);
      let r = 0;
      let g = 0;
      let b = 0;
      for (let i = 0; i < f.length; i += 3) { r += f[i]; g += f[i + 1]; b += f[i + 2]; }
      const area = (sensorW / layer.width) * (sensorH / layer.height);
      return luminance([r, g, b]) * area;
    }

    async function frame(rigDoc, emitters) {
      if (state.lost) return { lost: state.lost };
      const n = normalizeRig(rigDoc);
      renderer.setPlate(null);
      renderer.setRig(rigDoc);
      renderer.setEmitters(emitters);
      const t0 = performance.now();
      renderer.render({});
      // The first frame: the probes, starburst buckets, and splats it needs, drawn again until no ghost is placed from a probe that has not arrived.
      for (let k = 0; k < 8; k++) {
        await renderer.settled();
        renderer.render({});
        await device.queue.onSubmittedWorkDone();
        if (state.lost) return { lost: state.lost };
        if (!renderer.stats.provisional) break;
      }
      const firstS = (performance.now() - t0) / 1000;
      const t1 = performance.now();
      renderer.render({});
      await device.queue.onSubmittedWorkDone();
      const frameMs = performance.now() - t1;
      if (state.lost) return { lost: state.lost };
      // The canvas is read in the task that drew it, so the copy is of this frame's composite.
      renderer.render({});
      const png = canvas.toDataURL('image/png');
      await device.queue.onSubmittedWorkDone();
      const stats = renderer.stats;
      const ghostPaths = stats.ghosts.length;
      const ghostsDrawn = stats.ghosts.filter((g) => g.enabled).length;
      const scatterAcc = stats.edgeScatter ? stats.edgeScatter.accounting : null;
      const scatterSplats = stats.edgeScatter ? stats.edgeScatter.splats : 0;
      const layers = await renderer.renderLayers({ ghosts: true, starburst: true, glare: true, half: false });
      if (state.lost) return { lost: state.lost };
      const energy = { ghost: null, starburst: null, glare: null, scatter: null };
      for (const l of layers.layers) {
        if (l.key === 'ghosts') energy.ghost = layerEnergy(l, n.sensor.width, n.sensor.height);
        if (l.key === 'starburst') energy.starburst = layerEnergy(l, n.sensor.width, n.sensor.height);
        if (l.key === 'glare') energy.glare = layerEnergy(l, n.sensor.width, n.sensor.height);
      }
      const scatterOn = !!(scatterAcc && scatterSplats >= 0 && n.lens && (n.lens.edgeFinish && n.lens.edgeFinish !== 'none'));
      if (scatterOn) {
        energy.scatter = luminance(scatterAcc.inFrame);
        if (energy.glare !== null) energy.glare -= energy.scatter;
      }
      return {
        png,
        firstS,
        frameMs,
        ghostPaths,
        ghostsDrawn,
        energy,
        scatterSplats: scatterOn ? scatterSplats : null,
        walls: n.lens.walls ? n.lens.walls.length : 0,
        surfaces: n.lens.surfaces.length,
        wavelengths: renderer.stats.quality === 'real' ? Math.max(n.render.wavelengths, 13) : n.render.wavelengths,
        exposure: n.render.exposure,
        response: !!stats.response,
      };
    }

    return { geometry, frame };
  })();
}

// Evaluates an async expression in the page and resolves to its value, or rejects after timeoutMs.
async function evaluateAsync(client, expression, timeoutMs) {
  let timer = null;
  const timeout = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(`timed out after ${timeoutMs} ms`)), timeoutMs);
  });
  try {
    const result = await Promise.race([client.send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }), timeout]);
    if (result.exceptionDetails) {
      const text = result.exceptionDetails.exception?.description || result.exceptionDetails.text;
      throw new Error(`page evaluation failed: ${text}`);
    }
    return result.result.value;
  } finally {
    clearTimeout(timer);
  }
}

// One headless browser with the page set up; start() launches it, stop() kills it.
function createSession(executable, site, width, height) {
  let browser = null;
  let client = null;
  const errors = [];
  return {
    errors,
    async start() {
      browser = await launchBrowser(executable);
      // A path the server does not have gives a blank page of the server's origin, from which the modules import.
      const target = await openTab(browser.port, `http://127.0.0.1:${site.port}/tools/screenshots.blank`);
      client = new CdpClient(target.webSocketDebuggerUrl);
      await client.ready();
      await client.send('Runtime.enable');
      client.ws.addEventListener('message', (event) => {
        const message = JSON.parse(event.data);
        if (message.method === 'Runtime.exceptionThrown') {
          const detail = message.params.exceptionDetails;
          errors.push(`page exception: ${detail.exception?.description || detail.text}`);
        } else if (message.method === 'Runtime.consoleAPICalled' && message.params.type === 'error') {
          errors.push(`page console.error: ${message.params.args.map((a) => a.value ?? a.description).join(' ')}`);
        }
      });
      // The tab may still be on its first blank document; the modules need the server's origin.
      const deadline = Date.now() + INIT_TIMEOUT_MS;
      while (Date.now() < deadline) {
        const origin = await evaluateAsync(client, "document.readyState === 'complete' ? location.origin : ''", INIT_TIMEOUT_MS).catch(() => '');
        if (origin.startsWith('http')) break;
        await sleep(250);
      }
      await evaluateAsync(client, `(${pageMain.toString()})(${width}, ${height}); window.shots.then(() => true)`, INIT_TIMEOUT_MS);
    },
    geometry(rig) {
      return evaluateAsync(client, `window.shots.then((s) => s.geometry(${JSON.stringify(rig)}))`, INIT_TIMEOUT_MS);
    },
    frame(rig, emitters) {
      return evaluateAsync(client, `window.shots.then((s) => s.frame(${JSON.stringify(rig)}, ${JSON.stringify(emitters)}))`, FRAME_TIMEOUT_MS);
    },
    async stop() {
      if (client) client.close();
      if (browser) await browser.kill();
      client = null;
      browser = null;
    },
  };
}

// An emitter from the tangents of its x and y field angles, as the sources pane builds the manual source.
function emitter(tx, ty, radiance, radiusDeg) {
  const l = Math.hypot(tx, ty, 1);
  return { dir: [tx / l, ty / l, -1 / l], distanceMm: 1e9, radiance: [radiance, radiance, radiance], angularRadius: (radiusDeg * Math.PI) / 180 };
}

const tanDeg = (d) => Math.tan((d * Math.PI) / 180);
const atanDeg = (t) => (Math.atan(t) * 180) / Math.PI;

// The scene's emitter and the field angles in degrees it sits at.
function sceneEmitter(scene, geo, startup) {
  if (scene === 'axis') return { e: emitter(0, 0, SOURCE_RADIANCE, SOURCE_RADIUS_DEG), at: [0, 0] };
  if (scene === 'mid') return { e: emitter(tanDeg(MID_DEG[0]), tanDeg(MID_DEG[1]), SOURCE_RADIANCE, SOURCE_RADIUS_DEG), at: MID_DEG };
  if (scene === 'edge') {
    const tx = (EDGE_FRACTION * geo.width) / 2 / geo.eflX;
    const ty = (EDGE_FRACTION * geo.height) / 2 / geo.efl;
    return { e: emitter(tx, ty, SOURCE_RADIANCE, SOURCE_RADIUS_DEG), at: [atanDeg(tx), atanDeg(ty)] };
  }
  if (scene === 'outside') {
    const x = atanDeg(geo.width / 2 / geo.eflX) + OUTSIDE_PAST_DEG;
    return { e: emitter(tanDeg(x), 0, SOURCE_RADIANCE, SOURCE_RADIUS_DEG), at: [x, 0] };
  }
  if (scene === 'startup') return { e: emitter(tanDeg(startup.xDeg), tanDeg(startup.yDeg), startup.intensity, startup.sizeDeg), at: [startup.xDeg, startup.yDeg] };
  throw new Error(`unknown scene ${scene}`);
}

// The on variant of a rig document: the rig as saved plus the settings of ON_SETTINGS, nothing else.
function onVariant(rig) {
  const on = structuredClone(rig);
  on.iris = { ...on.iris, faceReflectance: ON_SETTINGS.faceReflectance };
  on.lens = { ...on.lens, barrel: { enabled: true, clearanceMm: ON_SETTINGS.barrelClearanceMm }, edgeFinish: ON_SETTINGS.edgeFinish };
  on.edgeScatter = { ...(on.edgeScatter || {}), maxSamples: ON_SETTINGS.maxSamples };
  on.sensor = { ...on.sensor, stack: structuredClone(ON_SETTINGS.stack) };
  return on;
}

const fmt = (v, digits = 4) => (v === null || v === undefined ? 'n/a' : Number(v).toPrecision(digits));

function indexText(args, results, notes) {
  const lines = [];
  lines.push('# Screenshots');
  lines.push('');
  lines.push(`Written by \`tools/screenshots.mjs\`. Each PNG is ${args.width} by ${args.height}: the browser engine's frame at the real quality (\`real_rig\` in \`engine/lensed-pack/src/draft.rs\`: no ghost culled, at least 13 wavelengths, \`starburst.fieldDependent\` on), with each rig's own starburst, glare, contamination, and sensor response settings, composited through \`fsDisplay\` at the rig's \`render.exposure\` with the viewport's default highlight rolloff and sRGB encoded, letterboxed to the canvas as the viewport fits a sensor of another aspect. The \`off\` variant is the rig as saved. The \`on\` variant adds the edge flare mechanisms and nothing else: \`iris.faceReflectance\` 0.05 (an assumption: no source gives the reflectance of an iris blade face), \`lens.barrel\` enabled at \`clearanceMm\` 0.25 (the default is 1 mm; the barrel's reflectance 0.053, roughness 55 nm, and finish \`none\` are its defaults), \`lens.edgeFinish\` \`anodized\` (diffuse reflectance 0.05, an assumption, docs/schema/edgefinish.md) with \`edgeScatter.maxSamples\` 65536 (the default is 4096), and \`sensor.stack\` of two N-BK7 plates, 1.45 mm and 0.8 mm, gaps of 0.5 mm, \`broadband-modern\` on every face (the glass, thickness, coating, and gaps are assumptions). A rig with a fixed \`sensor.z\` keeps it, so on those rigs the plates move the focus behind the sensor by about the sum of t (1 - 1 / n), 0.77 mm; rigs with \`sensor.z\` auto refocus with the plates.`);
  lines.push('');
  lines.push(`Scenes: one white source of radiance ${SOURCE_RADIANCE} and angular radius ${SOURCE_RADIUS_DEG} degrees on black at (0, 0) degrees (axis), (${MID_DEG.join(', ')}) degrees (mid), at the paraxial field edge 2 percent inside the frame corner along the diagonal (edge, from the sensor size and the paraxial focal lengths; for the fisheye and other lenses with strong distortion the source does not image at the corner), ${OUTSIDE_PAST_DEG} degrees past the paraxial frame edge on the long axis (outside), and the manual emitter of \`project/startup.lensedscene.json\` with its own position, intensity, and size (startup). Field angles of each lens are listed under its table.`);
  lines.push('');
  if (args.sourceDeg) lines.push(`The axis, mid, edge, and outside sources have an angular radius of ${args.sourceDeg} degrees (--source-deg).`);
  if (args.patch) lines.push(`Every frame merges ${JSON.stringify(args.patch)} into its rig one level deep (--patch).`);
  if (args.barrel) lines.push(`Every frame sets lens.barrel to ${JSON.stringify(args.barrel)} and drops the rig's own wall list (--barrel).`);
  if (args.exposure) lines.push(`Every frame is composited ${args.exposure} stops above its rig's render.exposure (--exposure).`);
  lines.push('Columns: first frame is the time to the first frame with every probe, starburst bucket, and splat in place (s); frame is a settled frame (ms); ghosts is the count of ghost paths that drew a mesh, of the paths enumerated; the energies are each layer\'s Rec. 709 luminance sum times its pixel area (mm^2), the flux units of the ghost meshes; scatter is `renderer.stats.edgeScatter.accounting.inFrame`, and glare is the glare layer less that scatter (the scatter draws into the glare layer). n/a: the layer was not drawn (its section off) or the variant has no edge finish.');
  if (notes.length) {
    lines.push('');
    for (const n of notes) lines.push(`- ${n}`);
  }
  for (const lens of results) {
    lines.push('');
    lines.push(`## ${lens.name}`);
    lines.push('');
    if (lens.error) {
      lines.push(`Skipped: ${lens.error}`);
      continue;
    }
    lines.push('| Scene | Variant | File | First frame s | Frame ms | Ghosts | Ghost | Starburst | Glare | Scatter |');
    lines.push('|---|---|---|---|---|---|---|---|---|---|');
    for (const r of lens.rows) {
      if (r.error) {
        lines.push(`| ${r.scene} | ${r.variant} | not written | | | | | | | ${r.error.replace(/\|/g, '/').replace(/\n/g, ' ')} |`);
        continue;
      }
      lines.push(`| ${r.scene} | ${r.variant} | ${r.file} | ${r.firstS.toFixed(2)} | ${r.frameMs.toFixed(1)} | ${r.ghostsDrawn} of ${r.ghostPaths} | ${fmt(r.energy.ghost)} | ${fmt(r.energy.starburst)} | ${fmt(r.energy.glare)} | ${fmt(r.energy.scatter)} |`);
    }
    const g = lens.geometry;
    const angles = Object.entries(lens.angles).map(([s, a]) => `${s} (${a[0].toFixed(2)}, ${a[1].toFixed(2)})`).join(', ');
    lines.push('');
    lines.push(`Rig \`${lens.source}\`; sensor ${g.width} by ${g.height} mm, ${g.cols} by ${g.rows}; paraxial efl ${g.efl.toFixed(2)} mm${Math.abs(g.eflX - g.efl) > 1e-6 ? `, x section ${g.eflX.toFixed(2)} mm` : ''}. Source field angles in degrees: ${angles}.${lens.onWalls !== null ? ` The on variant derives ${lens.onWalls} barrel walls.` : ''}${lens.zFixed ? ' sensor.z is fixed in the rig, so the plates of the on variant defocus the frame.' : ''}`);
  }
  lines.push('');
  return lines.join('\n');
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  await mkdir(args.out, { recursive: true });
  const executable = findBrowser();
  if (!executable) throw new Error('No browser found. Set LENSED_BROWSER to a Chromium based browser executable.');
  await sweepOrphans().catch((err) => console.error(`could not check for browsers left by earlier runs: ${err.message}`));
  // The startup scene of the project folder (docs/SCENE.md, Startup scene), read only when a run asks for the startup scene.
  const startupPath = join(ROOT, 'project/startup.lensedscene.json');
  const startup = args.scenes.includes('startup') && existsSync(startupPath) ? JSON.parse(await readFile(startupPath, 'utf8')).emitters.manual[0] : null;
  const site = await startStaticServer(ROOT);
  const session = createSession(executable, site, args.width, args.height);
  // Results of an earlier run with the same --results file, by lens name, and its notes.
  const prior = args.results && existsSync(args.results) ? JSON.parse(await readFile(args.results, 'utf8')) : { results: [], notes: [] };
  const priorRow = (lens, file) => {
    const entry = prior.results.find((x) => x.name === lens);
    const row = entry ? entry.rows.find((r) => r.file === file) : null;
    return row && !row.error && existsSync(join(args.out, file)) ? row : null;
  };
  const results = [];
  const notes = prior.notes.slice();
  // Lenses of the earlier run that this run does not draw are carried over, in the order of LENSES.
  const merged = () => LENSES.map((l) => results.find((x) => x.name === l.name) || prior.results.find((x) => x.name === l.name)).filter(Boolean);
  const save = async () => {
    await writeFile(indexPath, indexText(args, merged(), notes));
    if (args.results) await writeFile(args.results, JSON.stringify({ results: merged(), notes }, null, 1));
  };
  const indexPath = join(args.out, 'INDEX.md');
  try {
    await session.start();
    const lenses = args.lenses ? LENSES.filter((l) => args.lenses.includes(l.name)) : LENSES;
    for (const lens of lenses) {
      const entry = { name: lens.name, source: lens.rig || `${lens.scene}, inline rig`, rows: [], angles: {}, geometry: null, onWalls: null, error: null };
      results.push(entry);
      let rig;
      try {
        rig = lens.rig ? JSON.parse(await readFile(join(ROOT, lens.rig), 'utf8')) : JSON.parse(await readFile(join(ROOT, lens.scene), 'utf8')).rig;
        entry.geometry = await session.geometry(rig);
        entry.zFixed = typeof rig.sensor?.z === 'number';
      } catch (err) {
        entry.error = `the rig did not load: ${err.message}`;
        console.log(`${lens.name}: ${entry.error}`);
        continue;
      }
      for (const scene of args.scenes) {
        const { e, at } = sceneEmitter(scene, entry.geometry, startup);
        entry.angles[scene] = at;
        for (const variant of args.variants) {
          const file = `${lens.name}__${scene}__${variant}.png`;
          const row = { scene, variant, file, error: null };
          entry.rows.push(row);
          const base = variant === 'on' ? onVariant(rig) : rig;
          const lit = args.exposure ? { ...base, render: { ...base.render, exposure: (base.render?.exposure ?? 0) + args.exposure } } : base;
          const walled = args.barrel ? { ...lit, lens: { ...withoutWalls(lit.lens), barrel: { ...args.barrel } } } : lit;
          const doc = args.patch ? patched(walled, args.patch) : walled;
          const label = `${lens.name} ${scene} ${variant}`;
          const kept = priorRow(lens.name, file);
          if (kept) {
            Object.assign(row, kept);
            if (variant === 'on') entry.onWalls = kept.walls;
            console.log(`${label}: kept from the earlier run`);
            continue;
          }
          try {
            const out = await session.frame(doc, [e]);
            if (out.lost) throw new Error(`device lost: ${out.lost}`);
            const base64 = out.png.slice(out.png.indexOf(',') + 1);
            await writeFile(join(args.out, file), Buffer.from(base64, 'base64'));
            Object.assign(row, out, { png: undefined });
            if (variant === 'on') entry.onWalls = out.walls;
            console.log(`${label}: first ${out.firstS.toFixed(2)} s, frame ${out.frameMs.toFixed(1)} ms, ghosts ${out.ghostsDrawn}/${out.ghostPaths}, energy ${JSON.stringify(out.energy)}`);
          } catch (err) {
            row.error = err.message.split('\n')[0];
            console.log(`${label}: FAILED ${row.error}`);
            if (/lost|timed out/i.test(row.error)) {
              notes.push(`${label}: ${row.error}; the browser was started again for the next frame.`);
              await session.stop();
              await sleep(2000);
              await session.start();
            }
          }
          await save();
        }
      }
    }
    if (session.errors.length) {
      console.log(`page errors (${session.errors.length}):`);
      for (const e of session.errors.slice(0, 50)) console.log(`  ${e}`);
    }
  } finally {
    await save();
    await session.stop();
    await site.close();
  }
}

const isMain = process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url;
if (isMain) {
  main().catch((err) => {
    console.error(err);
    process.exitCode = 1;
  });
}
