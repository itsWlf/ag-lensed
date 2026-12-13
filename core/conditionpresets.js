// @ts-check
// Condition presets of a lens: a build quality and a wear level that, with one seed, write existing rig fields for the Imperfections group of the rig panel.
// Build sets the figure error of every glass surface (surface.figure, docs/schema/surfaces.md) and the rim finish (lens.edgeFinish, docs/schema/edgefinish.md).
// Wear sets the dust, scratches, smudge, and haze of the front and rear elements (rig.contamination, docs/schema/contamination.md); drops, the pane, and the inner dust are left as they are.
// Figure error is made when a surface is polished or molded and does not change with use, and contamination comes with use, so the two are separate choices.
// Pure module: the functions change a rig document in place or read one.

import { isAir } from './glass.js';

// The HeNe wavelength surface figure is specified at, in nm.
export const FIGURE_LAMBDA_NM = 632.8;
// Peak to valley over rms of a low order figure error: 2 sqrt 3 for defocus, the Zernike term that dominates polished irregularity.
export const FIGURE_PV_OVER_RMS = 2 * Math.sqrt(3);
// The share of its tolerance a surface's figure error reaches is drawn per surface from [FIGURE_SPREAD, 1]: a tolerance is the largest error a shop passes, and a lens's surfaces fall below it by different amounts.
export const FIGURE_SPREAD = 0.4;
// The irregularity cell length of a surface is its semi diameter times this, at least FIGURE_MIN_CELL_MM: figure error is the low order shape across the clear aperture.
export const FIGURE_CELL_PER_SEMI_DIAMETER = 0.5;
export const FIGURE_MIN_CELL_MM = 0.5;

// Build qualities: irregularity peak to valley in waves at 632.8 nm, the concentric ripple of an aspheric surface (amplitude in nm and period in mm), and the rim finish.
// Spherical and flat surfaces take no ripple: full aperture pitch polishing leaves none, while sub aperture polishing, diamond turning, and molding of aspheres leave rings.
// perfect is the design as drawn: no figure error and no rim finish.
export const BUILD_PRESETS = {
  perfect: { label: 'perfect', note: 'The design as drawn: no figure error and no rim scatter.', pvWaves: 0, rippleNm: 0, ripplePeriodMm: 0.5, edgeFinish: 'none' },
  precision: { label: 'precision', note: 'Surfaces to 1/10 wave, fine ripple on aspheres, inked rims.', pvWaves: 0.1, rippleNm: 3, ripplePeriodMm: 0.5, edgeFinish: 'inked' },
  standard: { label: 'standard', note: 'Surfaces to 1/4 wave, light ripple on aspheres, inked rims.', pvWaves: 0.25, rippleNm: 8, ripplePeriodMm: 0.5, edgeFinish: 'inked' },
  commercial: { label: 'commercial', note: 'Surfaces to 1/2 wave, molded ripple on aspheres, ground rims.', pvWaves: 0.5, rippleNm: 20, ripplePeriodMm: 0.5, edgeFinish: 'ground' },
  economy: { label: 'economy', note: 'Surfaces to 1 wave, strong ripple on aspheres, ground rims.', pvWaves: 1, rippleNm: 40, ripplePeriodMm: 1, edgeFinish: 'ground' },
};

// The components a wear level sets, with the fields it sets on each; a component a level leaves out is switched off.
export const WEAR_FIELDS = {
  dust: ['level', 'minSizeUm'],
  scratches: ['count', 'lengthMm', 'widthUm', 'angle', 'angleSpread', 'arcRadiusMm', 'strength'],
  smudge: ['radiusMm', 'thicknessNm', 'rmsNm', 'wipeAngle', 'ridgeCount'],
  haze: ['rmsNm', 'correlationUm'],
};

// Wear levels: the components on each element; dust levels are IEST-STD-CC1246E cleanliness levels.
// clean and used are the contamination presets clean and lightDust (core/contaminationpresets.js).
export const WEAR_PRESETS = {
  clean: { label: 'clean', note: 'No dust, marks, or film on either element.', front: {}, rear: {} },
  used: {
    label: 'used', note: 'Light dust on the front element.',
    front: { dust: { level: 600, minSizeUm: 50 } },
    rear: {},
  },
  worn: {
    label: 'worn', note: 'Dust on both elements and a few cleaning marks on the front.',
    front: {
      dust: { level: 800, minSizeUm: 50 },
      scratches: { count: 12, lengthMm: 10, widthUm: 2, angle: 30, angleSpread: 60, arcRadiusMm: 150, strength: 0.5 },
    },
    rear: { dust: { level: 400, minSizeUm: 50 } },
  },
  neglected: {
    label: 'neglected', note: 'Dust on both elements, cleaning marks, a smear, and a light film on the front.',
    front: {
      dust: { level: 1000, minSizeUm: 50 },
      scratches: { count: 40, lengthMm: 12, widthUm: 3, angle: 30, angleSpread: 90, arcRadiusMm: 150, strength: 0.6 },
      smudge: { radiusMm: 10, thicknessNm: 200, rmsNm: 40, wipeAngle: 45, ridgeCount: 30 },
      haze: { rmsNm: 4, correlationUm: 2 },
    },
    rear: { dust: { level: 600, minSizeUm: 50 } },
  },
};

// The seed of each contamination component is the condition seed plus this offset; with seed 0 they are the element defaults of the schema.
export const WEAR_SEED_OFFSETS = {
  front: { dust: 1, scratches: 2, smudge: 3 },
  rear: { dust: 11, scratches: 12, smudge: 13 },
};

// The largest condition seed, so that every surface seed, the seed plus the surface index, stays a 32 bit integer.
export const CONDITION_SEED_MAX = 2 ** 32 - 1 - 1024;

// A number in [0, 1) from a seed and a salt (a 32 bit integer hash after mulberry32).
function unit(seed, salt) {
  let t = (seed + Math.imul(salt, 0x9e3779b9)) >>> 0;
  t = Math.imul(t ^ (t >>> 15), t | 1);
  t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
}

const round = (v, digits) => Number(v.toFixed(digits));

// True when surface k of a list has a figure: every surface but the stop and a surface with air on both sides.
export function figuredSurface(surfaces, k) {
  const s = surfaces[k];
  if (s.type === 'stop') return false;
  const before = k === 0 ? 'air' : surfaces[k - 1].glass;
  return !(isAir(before) && isAir(s.glass));
}

// The figure a build quality gives surface k for a condition seed, or null for none.
export function buildFigure(surfaces, k, name, seed) {
  const b = BUILD_PRESETS[name];
  if (!b || b.pvWaves === 0) return null;
  const s = surfaces[k];
  const k0 = seed + k;
  const rms = (b.pvWaves * FIGURE_LAMBDA_NM) / FIGURE_PV_OVER_RMS;
  const share = (salt) => FIGURE_SPREAD + (1 - FIGURE_SPREAD) * unit(k0, salt);
  return {
    ringsNm: s.type === 'asphere' ? round(b.rippleNm * share(2), 1) : 0,
    ringsPeriodMm: b.ripplePeriodMm,
    irregularityNm: round(rms * share(1), 1),
    irregularityMm: round(Math.max(FIGURE_MIN_CELL_MM, FIGURE_CELL_PER_SEMI_DIAMETER * (s.semiDiameter || 0)), 2),
    seed: k0,
  };
}

// Writes a build quality into a rig document: the figure of every glass surface, and the rim finish with the edge scatter switched on for a finish.
// Surface rim finishes are removed, so the lens finish applies to every rim.
export function applyBuild(doc, name, seed) {
  const b = BUILD_PRESETS[name];
  if (!b) throw new Error(`condition: no build quality ${name}`);
  const surfaces = doc.lens.surfaces;
  surfaces.forEach((s, k) => {
    delete s.edgeFinish;
    const f = figuredSurface(surfaces, k) ? buildFigure(surfaces, k, name, seed) : null;
    if (f) s.figure = f;
    else delete s.figure;
  });
  if (b.edgeFinish === 'none') delete doc.lens.edgeFinish;
  else {
    doc.lens.edgeFinish = b.edgeFinish;
    doc.edgeScatter = { ...(doc.edgeScatter || {}), enabled: true };
  }
}

// The build quality a rig document matches for a condition seed, or 'custom'.
export function buildOf(doc, seed) {
  const surfaces = doc.lens.surfaces;
  if (surfaces.some((s) => s.edgeFinish !== undefined)) return 'custom';
  const finish = doc.lens.edgeFinish ?? 'none';
  for (const [name, b] of Object.entries(BUILD_PRESETS)) {
    if (b.edgeFinish !== finish) continue;
    if (finish !== 'none' && doc.edgeScatter?.enabled === false) continue;
    const same = surfaces.every((s, k) => {
      if (!figuredSurface(surfaces, k)) return !s.figure;
      const want = buildFigure(surfaces, k, name, seed);
      if (!want) return !s.figure;
      return !!s.figure && Object.entries(want).every(([key, v]) => s.figure[key] === v);
    });
    if (same) return name;
  }
  return 'custom';
}

// Writes a wear level into a rig document: the dust, scratches, smudge, and haze of both elements, their seeds from the condition seed, and contamination switched on.
export function applyWear(doc, name, seed) {
  const w = WEAR_PRESETS[name];
  if (!w) throw new Error(`condition: no wear level ${name}`);
  const c = doc.contamination = { ...(doc.contamination || {}) };
  c.enabled = true;
  for (const element of ['front', 'rear']) {
    const e = c[element] = { ...(c[element] || {}) };
    for (const kind of Object.keys(WEAR_FIELDS)) {
      const set = w[element][kind];
      const comp = e[kind] = { ...(e[kind] || {}), enabled: !!set };
      if (set) Object.assign(comp, set);
      const offset = WEAR_SEED_OFFSETS[element][kind];
      if (offset !== undefined) comp.seed = seed + offset;
    }
  }
}

// The wear level a rig document matches for a condition seed, or 'custom'; contamination switched off reads as clean.
export function wearOf(doc, seed) {
  const c = doc.contamination;
  const on = (element, kind) => !!c?.[element]?.[kind]?.enabled;
  if (!c || c.enabled === false || ['front', 'rear'].every((e) => Object.keys(WEAR_FIELDS).every((k) => !on(e, k)))) return 'clean';
  for (const [name, w] of Object.entries(WEAR_PRESETS)) {
    const same = ['front', 'rear'].every((element) => Object.keys(WEAR_FIELDS).every((kind) => {
      const set = w[element][kind];
      if (!set) return !on(element, kind);
      const comp = c[element][kind];
      const offset = WEAR_SEED_OFFSETS[element][kind];
      return on(element, kind) && Object.entries(set).every(([key, v]) => comp[key] === v) && (offset === undefined || comp.seed === seed + offset);
    }));
    if (same) return name;
  }
  return 'custom';
}

// The condition seed a rig document carries: the seed of its first figured surface less that surface's index, else the front dust seed less its offset, else null.
export function conditionSeed(doc) {
  const surfaces = doc.lens.surfaces;
  const k = surfaces.findIndex((s, i) => figuredSurface(surfaces, i) && s.figure && Number.isInteger(s.figure.seed));
  if (k >= 0) return Math.max(0, surfaces[k].figure.seed - k);
  const dust = doc.contamination?.front?.dust;
  if (dust?.enabled && Number.isInteger(dust.seed)) return Math.max(0, dust.seed - WEAR_SEED_OFFSETS.front.dust);
  return null;
}

// Rerolls a rig document to a new condition seed: a build or wear level it matches is written again with the new seed, and figures and contamination that match none keep their values and take the new seeds.
export function reseedCondition(doc, seed) {
  const old = conditionSeed(doc) ?? seed;
  const build = buildOf(doc, old);
  const wear = wearOf(doc, old);
  if (build !== 'custom') applyBuild(doc, build, seed);
  else doc.lens.surfaces.forEach((s, k) => { if (s.figure && figuredSurface(doc.lens.surfaces, k)) s.figure.seed = seed + k; });
  // Contamination that reads custom or clean keeps its values and takes the new seeds.
  if (wear === 'custom' || wear === 'clean') {
    for (const element of ['front', 'rear']) {
      for (const [kind, offset] of Object.entries(WEAR_SEED_OFFSETS[element])) {
        const comp = doc.contamination?.[element]?.[kind];
        if (comp) comp.seed = seed + offset;
      }
    }
  } else applyWear(doc, wear, seed);
}
