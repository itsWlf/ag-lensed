// Stands in for the app opening a Nuke link scene, for test_nuke_switches.py: reads the scene on stdin and writes the rig document the app holds after loading it.
// The steps are core normalizeScene, then those of docFromRig in host/web/app.js: normalizeRig, the derived fields left out, and an automatic sensor plane kept automatic.
// Usage: node nuke_link_app.mjs REPO_ROOT < scene.json
import { pathToFileURL } from 'node:url';
import path from 'node:path';

const root = process.argv[2];
const { normalizeScene } = await import(pathToFileURL(path.join(root, 'core', 'scene.js')).href);
const { normalizeRig, wallsAreBarrels } = await import(pathToFileURL(path.join(root, 'core', 'rig.js')).href);

let text = '';
for await (const chunk of process.stdin) text += chunk;
const scene = JSON.parse(text);
delete scene.link;
const input = normalizeScene(scene).rig;
const rig = normalizeRig(input);
const doc = JSON.parse(JSON.stringify(rig));
for (const s of doc.lens.surfaces) delete s.vertexZ;
delete doc.lens.irisScale;
if (rig.lens.wallsFromBarrel || input?.lens?.wallsFromBarrel) delete doc.lens.walls;
else if (wallsAreBarrels(doc)) delete doc.lens.walls;
const z = scene.rig?.sensor?.z;
if (z === undefined || z === 'auto') doc.sensor.z = 'auto';
process.stdout.write(JSON.stringify({ doc, frame: normalizeScene(scene).frame }));
