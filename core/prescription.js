// @ts-check
// Lens prescriptions: pbrt lens file parsing and writing, Zemax .zmx surface import, anamorphic patent table import, surface layout.
// surfacesFromPbrt, surfacesToPbrt, and surfacesFromZemaxText call the Rust core (engine/lensed-core/src/prescription.rs) through the WebAssembly module of core/wasm.js.
// decodeZemaxBytes, surfacesFromAnamorphicTable, layoutSurfaces, and stopIndex are computed here.
// Pure module, no DOM, no fetch.

import { CATALOG } from './glass.js';
import { ASPHERE_MAX_COEFFICIENTS } from './trace.js';
import { wasm } from './wasm.js';

// pbrt lens file format, confirmed from the pbrt-v4 source, src/pbrt/cameras.cpp, RealisticCamera.
// https://github.com/mmp/pbrt-v4/blob/master/src/pbrt/cameras.cpp
// RealisticCamera::Create reads the file with ReadFloatFile, which collects every number and skips `#` comments, and requires a multiple of four values.
// The constructor reads each group of four as curvatureRadius, thickness, eta, apertureDiameter, in millimeters (it divides lengths by 1000 to get meters).
// Rows are ordered from the scene side to the film side: TraceLensesFromScene walks the elements from index 0 upward, starting at the front of the lens.
// In pbrt lens space light from the scene travels toward +z and the sphere center is at elementZ + curvatureRadius, so a positive radius has its center toward the film.
// That is the same radius sign as the Lensed lens frame.
// Thickness is the axial distance from this surface's vertex to the next one; the constructor overwrites the last row's thickness with the focused lens to film distance.
// Eta is the index of the medium after the surface (TraceLensesFromScene refracts from elementInterfaces[i - 1].eta into elementInterfaces[i].eta), and an eta of 0 is treated as 1.
// A curvature radius of 0 marks the aperture stop, which is a plane that does not refract; its eta is 0 in the shipped files.
// pbrt stores apertureDiameter / 2 as the element's aperture radius, so the fourth column is a full diameter.

// Abbe number given to every glass parsed from a pbrt file, which carries only one index per glass.
export const PBRT_DEFAULT_ABBE = 60;

// Radius written for flat surfaces in pbrt output, since pbrt reserves 0 for the stop.
export const PBRT_FLAT_RADIUS = 1e7;

// Parses a pbrt lens file into rig surfaces.
// Each index other than 1 becomes {n, v} with v = PBRT_DEFAULT_ABBE.
// pbrt files carry only the index at one wavelength, so catalog glasses should be assigned by hand where the index matches one.
// Surfaces get no coating, since pbrt files carry none.
export function surfacesFromPbrt(text) {
  return JSON.parse(wasm().prescription_from_pbrt(String(text)));
}

// Writes rig surfaces as a pbrt lens file.
// Glass is written as its index at the d line (587.5618 nm), air as 1, and air after the stop as 0 to match the pbrt files.
// Flat surfaces are written with radius PBRT_FLAT_RADIUS, and every number with 10 significant digits.
// Coatings and Abbe numbers are not representable and are dropped.
export function surfacesToPbrt(surfaces) {
  return wasm().prescription_to_pbrt(JSON.stringify(surfaces));
}

// Zemax OpticStudio lens files (.zmx), sequential mode, as plain text.
// A .zmx file lists one SURF block per surface, from the object surface (SURF 0) to the image surface (the last block), with one keyword per line.
// The format has no published specification; the keywords read here are as OpticStudio writes them:
// UNIT: the first token is the lens unit, MM, CM, IN, or METER.
// TYPE: STANDARD (sphere or conic) or EVENASPH (even asphere); other surface types, including ODDASPH (odd asphere terms), are rejected.
// CURV: curvature in 1 / lens unit, 0 for a flat surface.
// DISZ: thickness to the next surface; INFINITY is accepted only on the object surface.
// GLAS: glass name, then two flags, then nd and vd; a model glass is named ___BLANK, and a missing GLAS line means air.
// DIAM: semi diameter.
// CONI: conic constant.
// PARM n: for EVENASPH, parameter n is the coefficient of r^(2n), so PARM 2 to PARM 8 are A4 to A16 (OpticStudio's Even Asphere has PARM 1 to 8); PARM 9 to 11 are read as A18 to A22.
// STOP: marks the aperture stop.
// The object and image surfaces are dropped, and the last lens surface keeps its distance to the image as its thickness.
// Lengths are converted to millimeters: a coefficient of r^(2n) scales by unit^(1 - 2n).
// OpticStudio often writes .zmx files as UTF-16; the caller decodes the file to a string first.

// Decodes the bytes of a .zmx file to a string: UTF-16 little or big endian when it starts with a byte order mark or has a zero in every other byte of its start, else UTF-8.
export function decodeZemaxBytes(bytes) {
  const b = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  let encoding = 'utf-8';
  if (b[0] === 0xff && b[1] === 0xfe) encoding = 'utf-16le';
  else if (b[0] === 0xfe && b[1] === 0xff) encoding = 'utf-16be';
  else if (b.length >= 4 && b[1] === 0 && b[3] === 0 && b[0] !== 0) encoding = 'utf-16le';
  else if (b.length >= 4 && b[0] === 0 && b[2] === 0 && b[1] !== 0) encoding = 'utf-16be';
  return new TextDecoder(encoding).decode(b).replace(/^﻿/, '');
}

// Parses the surface table of a Zemax .zmx file into rig surfaces.
// STANDARD surfaces become sphere or flat surfaces, or asphere surfaces when CONI is nonzero, and EVENASPH surfaces become asphere surfaces.
// Glass names in the catalog of core/glass.js are kept; other glasses become {n, v} from the nd and vd on the GLAS line.
// A stop on a flat surface becomes the stop; a stop on a curved surface becomes a stop of thickness 0 at its vertex followed by the curved surface.
// Surfaces get no coating, since the coating names in a .zmx file refer to OpticStudio's coating file.
// Throws on surface types, glasses, or asphere terms that the rig cannot represent, naming the surface.
export function surfacesFromZemaxText(text) {
  return JSON.parse(wasm().prescription_from_zemax_text(String(text)));
}

// Anamorphic patent table intermediate format, one JSON file per patent example.
// {meta: {patent, example, title, maker, designer, year, eflX, eflY, fNumber or tStop, squeeze, format, focusPosition, notes}, surfaces: [row, ...]}.
// Each row: rY (radius in the y z section, null for flat), rX (radius in the x z section, null for flat, "same" for rotationally symmetric), thickness, nd, vd (nd null for air), glassName, semiDiameter, stop, kind, conic, coefficients, coefficientsX, coefficientsY, patentLabel.
// Radii follow the sign convention of docs/ARCHITECTURE.md and rows run from the scene side.
// Leading rows whose patentLabel names the object and trailing rows whose patentLabel names the image are dropped with a warning; a curved image surface (a patent's stand in for a curved object surface) is not part of the lens.
// The surface type follows the radii, not `kind`: patent tables label some cylinders by the wrong direction (US 2020/0264412 A1 Table 1 labels S7 to S12 "X Cyl" with only Y radii, and its drawing confirms the Y radii).
// A row whose kind disagrees with its radii gets a warning.

// Abbe number assumed for a patent glass that gives nd but no vd.
export const PATENT_DEFAULT_ABBE = 60;

// Largest differences in nd and vd for a patent glass to take a catalog name, from docs/LENSES.md.
export const GLASS_ND_TOLERANCE = 0.002;
export const GLASS_VD_TOLERANCE = 1.0;

// Returns a catalog name for a patent glass, or null.
// A name that matches a catalog name with punctuation and case ignored (SFPL51 and S-FPL51) is taken when its nd and vd agree within the tolerances; otherwise any catalog glass whose nd and vd agree is taken.
function catalogGlassFor(name, nd, vd) {
  const key = (x) => String(x).toUpperCase().replace(/[^A-Z0-9]/g, '');
  const agrees = (g) => Math.abs(g.nd - nd) <= GLASS_ND_TOLERANCE && (vd === null || Math.abs(g.vd - vd) <= GLASS_VD_TOLERANCE);
  if (name) {
    const hit = Object.keys(CATALOG).find((k) => key(k) === key(name));
    if (hit && agrees(CATALOG[hit])) return hit;
  }
  if (vd === null) return null;
  return Object.keys(CATALOG).find((k) => agrees(CATALOG[k])) || null;
}

// Returns the radius of one section of a row: 0 for null (flat), the number otherwise.
function sectionRadius(value, label, what) {
  if (value === null || value === undefined || value === 0) return 0;
  if (typeof value !== 'number' || !Number.isFinite(value)) throw new Error(`anamorphic table: ${label}: ${what} must be a number or null, read ${JSON.stringify(value)}`);
  return value;
}

// Kinds a row may carry, each with the surface types its radii are expected to give.
const ANAMORPHIC_KINDS = {
  sphere: ['sphere', 'asphere'],
  asphere: ['asphere', 'sphere'],
  flat: ['flat'],
  cylX: ['cylinder:x'],
  cylY: ['cylinder:y'],
  toroid: ['biconic'],
};

// Maps an anamorphic patent table (the intermediate format above) to rig surfaces.
// Both radii flat: flat.
// Equal radii: sphere, or asphere when the row is kind "asphere" or carries a nonzero conic or coefficients ([A4, A6, ...] as in the rig).
// rY flat and rX finite: cylinder with its power in x (axis 0); rX flat and rY finite: cylinder with its power in y (axis pi / 2).
// Two different finite radii: biconic with radiusX = rX and radiusY = rY (axis 0), conicX and conicY from the row's conicX and conicY, else its conic.
// A stop row on a flat surface becomes the stop; a stop row on a curved surface becomes a stop of thickness 0 followed by the surface, as surfacesFromZemaxText does.
// Glass: air when nd is null, a catalog name per catalogGlassFor, else {n: nd, v: vd}; a glass without vd gets PATENT_DEFAULT_ABBE and a warning.
// A row of kind "sphere" or "asphere" with one radius null and the other finite is read as rotationally symmetric, with a warning, since some tables print a spherical radius in one column only.
// A table without a stop row gets a stop of thickness 0 in front of the first surface, with a warning.
// semiDiameter is copied when the row gives one and is null otherwise, for the caller to fill.
// Surfaces get no coating.
// Throws naming the row for an anamorphic asphere (kind "anamorphicAsphere", coefficientsX, or coefficientsY) and for aspheric terms on a surface with two different radii, which no rig surface type represents.
// Returns {surfaces, warnings}.
export function surfacesFromAnamorphicTable(json) {
  if (!json || !Array.isArray(json.surfaces) || json.surfaces.length === 0) throw new Error('anamorphic table: no surfaces');
  const surfaces = [];
  const warnings = [];
  const rows = json.surfaces;
  let first = 0;
  let end = rows.length;
  const named = (row, re) => typeof row.patentLabel === 'string' && re.test(row.patentLabel);
  while (first < end && named(rows[first], /object/i)) warnings.push(`row ${first} (${rows[first++].patentLabel}): object row dropped`);
  while (end > first && named(rows[end - 1], /image/i)) warnings.push(`row ${end - 1} (${rows[--end].patentLabel}): image row dropped`);
  /** @type {string | { n: number, v: number }} */
  let previousGlass = 'air';
  rows.slice(first, end).forEach((row, j) => {
    const i = first + j;
    const label = row.patentLabel ? `row ${i} (${row.patentLabel})` : `row ${i}`;
    let ry = sectionRadius(row.rY, label, 'rY');
    let rx = row.rX === 'same' ? ry : sectionRadius(row.rX, label, 'rX');
    if ((row.kind === 'sphere' || row.kind === 'asphere') && (rx === 0) !== (ry === 0)) {
      warnings.push(`${label}: kind ${row.kind} with one radius only, read as rotationally symmetric`);
      rx = ry = rx || ry;
    }
    const thickness = row.thickness;
    if (typeof thickness !== 'number' || !Number.isFinite(thickness) || thickness < 0) throw new Error(`anamorphic table: ${label}: thickness must be a number >= 0`);
    if (row.coefficientsX || row.coefficientsY || row.kind === 'anamorphicAsphere') {
      throw new Error(`anamorphic table: ${label}: anamorphic aspheres (separate x and y coefficients) are not supported`);
    }
    const coefficients = Array.isArray(row.coefficients) ? row.coefficients : [];
    if (coefficients.length > ASPHERE_MAX_COEFFICIENTS) throw new Error(`anamorphic table: ${label}: more than ${ASPHERE_MAX_COEFFICIENTS} asphere coefficients`);
    const hasTerms = coefficients.some((c) => c !== 0);

    /** @type {string | { n: number, v: number }} */
    let glass = 'air';
    if (row.nd !== null && row.nd !== undefined) {
      const vd = typeof row.vd === 'number' ? row.vd : null;
      const name = catalogGlassFor(row.glassName, row.nd, vd);
      if (name) glass = name;
      else {
        glass = { n: row.nd, v: vd ?? PATENT_DEFAULT_ABBE };
        if (vd === null) warnings.push(`${label}: no vd, Abbe number ${PATENT_DEFAULT_ABBE} assumed`);
      }
    }
    const semiDiameter = typeof row.semiDiameter === 'number' && row.semiDiameter > 0 ? row.semiDiameter : null;

    let surface;
    if (rx === 0 && ry === 0) {
      surface = { type: 'flat', radius: 0 };
    } else if (rx === ry) {
      const conic = typeof row.conic === 'number' ? row.conic : 0;
      surface = row.kind === 'asphere' || hasTerms || conic !== 0
        ? { type: 'asphere', radius: ry, conic, coefficients: coefficients.slice() }
        : { type: 'sphere', radius: ry };
    } else if (hasTerms) {
      throw new Error(`anamorphic table: ${label}: aspheric terms on a surface with different x and y radii are not supported`);
    } else if (ry === 0) {
      surface = { type: 'cylinder', radius: rx, axis: 0 };
    } else if (rx === 0) {
      surface = { type: 'cylinder', radius: ry, axis: Math.PI / 2 };
    } else {
      const conic = typeof row.conic === 'number' ? row.conic : 0;
      surface = { type: 'biconic', radius: 0, radiusX: rx, radiusY: ry, conicX: row.conicX ?? conic, conicY: row.conicY ?? conic, axis: 0 };
    }

    const expected = ANAMORPHIC_KINDS[row.kind];
    const got = surface.type === 'cylinder' ? `cylinder:${surface.axis === 0 ? 'x' : 'y'}` : surface.type;
    if (expected && !expected.includes(got)) warnings.push(`${label}: kind ${row.kind} but the radii give ${got}`);

    const out = { ...surface, thickness, glass, semiDiameter, coating: { type: 'none' } };
    if (row.stop && surface.type === 'flat') {
      surfaces.push({ ...out, type: 'stop' });
    } else if (row.stop) {
      surfaces.push({ type: 'stop', radius: 0, thickness: 0, glass: previousGlass, semiDiameter, coating: { type: 'none' } });
      surfaces.push(out);
    } else {
      surfaces.push(out);
    }
    previousGlass = glass;
  });
  const stops = surfaces.filter((x) => x.type === 'stop').length;
  if (stops === 0) {
    surfaces.unshift({ type: 'stop', radius: 0, thickness: 0, glass: 'air', semiDiameter: null, coating: { type: 'none' } });
    warnings.push('no stop row, a stop was placed in front of the first surface');
  } else if (stops > 1) {
    throw new Error(`anamorphic table: at most one row may be the stop, found ${stops}`);
  }
  return { surfaces, warnings };
}

// Returns a deep copy of the surfaces with `vertexZ` on each: the sum of thicknesses of the surfaces before it.
export function layoutSurfaces(surfaces) {
  let z = 0;
  return surfaces.map((s) => {
    const copy = structuredClone(s);
    copy.vertexZ = z;
    z += s.thickness;
    return copy;
  });
}

// Returns the index of the stop surface or -1.
export function stopIndex(surfaces) {
  return surfaces.findIndex((s) => s.type === 'stop');
}
