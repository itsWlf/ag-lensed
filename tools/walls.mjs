#!/usr/bin/env node
// Prints the walls a rig's lens.barrel stands for (core/rig.js barrelWalls, docs/schema/barrel.md), as a rig patch for inspection or for writing an explicit lens.walls list by hand; it never changes a rig file.
// Usage: node tools/walls.mjs <rig.json> [--clearance <mm>] [--throat-diameter <mm> --flange <mm>]
// The walls are those the engine derives with the barrel enabled: one per air gap between two surfaces, radius the larger semi diameter of the two plus the clearance, from the rim of the first surface to the rim of the second, and a mount throat from the last rim to the sensor at the larger of the last semi diameter and the frame's half diagonal plus the clearance.
// --clearance takes the place of the rig's lens.barrel.clearanceMm (its default when the rig has no barrel).
// A mount throat given by its diameter and the flange focal distance takes the place of the derived throat, and it runs from the flange plane (the sensor z less the flange focal distance) or the last rim, whichever lies behind the other, to the sensor.

import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

import { normalizeRig, barrelWalls, wallGap, BARREL_DEFAULTS } from '../core/rig.js';
import { surfaceSagZ } from '../core/trace.js';

// z of a surface at its rim, in the y z plane (x = 0); the vertex z where the sag is not defined there.
function rimZ(s) {
  const z = surfaceSagZ(s, 0, s.semiDiameter);
  return Number.isFinite(z) ? z : s.vertexZ;
}

// Returns the walls of a raw rig's barrel at `clearanceMm` (the rig's lens.barrel, enabled, with that clearance), with the mount throat from `throat` ({throatDiameterMm, flangeMm}) in place of the derived one when it is given.
export function wallsFor(raw, clearanceMm, throat = null) {
  if (!(clearanceMm > 0)) throw new Error('walls: the clearance must be a number of millimeters > 0');
  const barrel = { ...BARREL_DEFAULTS, ...(raw.lens.barrel || {}), enabled: true, clearanceMm };
  const rig = normalizeRig({ ...raw, lens: { ...raw.lens, walls: undefined, barrel: undefined } });
  const surfaces = rig.lens.surfaces;
  let walls = barrelWalls(surfaces, rig.sensor, barrel);
  if (throat) {
    const last = surfaces[surfaces.length - 1];
    walls = walls.filter((w) => wallGap(surfaces, w) !== surfaces.length - 1);
    const radius = throat.throatDiameterMm / 2;
    const zStart = Math.max(last.vertexZ, rimZ(last), rig.sensor.z - throat.flangeMm);
    const zEnd = rig.sensor.z;
    const up = (x) => {
      let v = Math.ceil(x * 1e4) / 1e4;
      while (v < x) v = (Math.round(v * 1e4) + 1) / 1e4;
      return v;
    };
    const down = (x) => {
      let v = Math.floor(x * 1e4) / 1e4;
      while (v > x) v = (Math.round(v * 1e4) - 1) / 1e4;
      return v;
    };
    if (radius > last.semiDiameter && zEnd > zStart) {
      walls.push({ reflectance: barrel.reflectance, roughnessNm: barrel.roughnessNm, radiusMm: Math.round(radius * 1e4) / 1e4, zStartMm: up(zStart), zEndMm: down(zEnd), finish: barrel.finish });
    }
  }
  return walls;
}

function arg(argv, name) {
  const i = argv.indexOf(name);
  return i >= 0 ? argv[i + 1] : undefined;
}

function main(argv) {
  const file = argv[0];
  if (!file) {
    console.error('usage: node tools/walls.mjs <rig.json> [--clearance <mm>] [--throat-diameter <mm> --flange <mm>]');
    process.exitCode = 1;
    return;
  }
  const raw = JSON.parse(readFileSync(file, 'utf8'));
  const clearance = arg(argv, '--clearance') !== undefined ? Number(arg(argv, '--clearance')) : (raw.lens.barrel?.clearanceMm ?? BARREL_DEFAULTS.clearanceMm);
  let throat = null;
  if (arg(argv, '--throat-diameter') !== undefined) {
    throat = { throatDiameterMm: Number(arg(argv, '--throat-diameter')), flangeMm: Number(arg(argv, '--flange')) };
    if (!(throat.throatDiameterMm > 0 && throat.flangeMm > 0)) throw new Error('walls: --throat-diameter and --flange need positive numbers of millimeters');
  }
  console.log(JSON.stringify({ lens: { walls: wallsFor(raw, clearance, throat) } }, null, 2));
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) main(process.argv.slice(2));
