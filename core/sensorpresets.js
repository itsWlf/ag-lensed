// @ts-check
// Sensor noise and film grain presets (docs/schema/sensor.md, sensor presets): values of existing rig fields derived from published measurements.
// The presets live in core/sensorpresets.json, plain data that any host can read; this module reads a parsed copy and changes or matches a rig document.
// A grain preset sets sensor.grain.radiusUm; a noise preset sets the photosite full well and electrons per unit and the noise terms; both switch their section on.
// Pure module: no file or network access, the host passes the parsed data.

import { grainMoments } from './response.js';

// Diameter of the circular microdensitometer aperture that film granularity is published for, in micrometers.
export const GRANULARITY_APERTURE_UM = 48;

// Side of the square of the same area as that aperture: 24 sqrt(pi) micrometers.
export const GRANULARITY_SQUARE_UM = (GRANULARITY_APERTURE_UM / 2) * Math.sqrt(Math.PI);

// Density at which film granularity is published.
export const GRANULARITY_DENSITY = 1;

// Relative tolerance within which a rig's value matches a preset's.
export const PRESET_MATCH_TOLERANCE = 1e-6;

// Returns the RMS density granularity at density 1 of grains of radius r micrometers over the published aperture, from the Boolean model table of core/response.js.
// The density standard deviation over an area is F / ln(10), F the standard deviation of the covered fraction over q (grainMoments), and depends on the area only when the grains are small against it (Selwyn 1935).
export function granularityOf(radiusUm) {
  const [m] = grainMoments(radiusUm / GRANULARITY_SQUARE_UM, [GRANULARITY_DENSITY]);
  return m.F / Math.LN10;
}

// Returns the grain radius in micrometers whose granularityOf is sigma, by bisection in log radius.
export function radiusForGranularity(sigma) {
  let lo = 1e-4;
  let hi = 20;
  for (let i = 0; i < 80; i++) {
    const mid = Math.sqrt(lo * hi);
    if (granularityOf(mid) < sigma) lo = mid;
    else hi = mid;
  }
  return Math.sqrt(lo * hi);
}

// Returns the menu entries of one kind ('grain' or 'noise'): {key, label, note, fields, preset, setting}.
// A noise preset with several settings gives one entry per setting, keyed "<id>/<setting id>" and labeled "<label>, <setting label>".
export function presetEntries(data, kind) {
  const section = data?.[kind];
  if (!section) return [];
  if (kind === 'grain') {
    return section.presets.map((p) => ({ key: p.id, label: p.label, note: grainNote(p), fields: p.fields, preset: p, setting: null }));
  }
  return section.presets.flatMap((p) => p.settings.map((s) => ({
    key: p.settings.length > 1 ? `${p.id}/${s.id}` : p.id,
    label: p.settings.length > 1 ? `${p.label}, ${s.label}` : p.label,
    note: noiseNote(p, s),
    fields: s.fields,
    preset: p,
    setting: s,
  })));
}

// The tooltip of a grain preset: the maker and label, its kind and gauges, the published granularity, and the source.
function grainNote(p) {
  const g = p.published.granularity;
  const value = g.every((v) => v === g[0]) ? `${g[0]}` : `${g.join(', ')} (RGB)`;
  const s = p.sources[0];
  return `${p.maker} ${p.label}, ${p.kind}, ${p.formats.join(', ')}: RMS granularity ${value}, ${s.publication || s.title}.`;
}

// The tooltip of a noise preset: the sensor, the camera measured, its pixel pitch, and the published electrons.
function noiseNote(p, s) {
  const pub = s.published;
  return `${p.sensor} in the ${p.camera} ${p.model}, ${p.pixelPitchUm} micrometer pixels: read noise ${pub.temporalDarkNoiseElectrons} e-, saturation ${pub.saturationElectrons} e- (EMVA 1288).`;
}

// Returns the value of a dotted path in an object.
function getPath(obj, path) {
  return path.split('.').reduce((o, k) => (o == null ? undefined : o[k]), obj);
}

// Sets the value of a dotted path in an object, creating objects on the way.
function setPath(obj, path, value) {
  const keys = path.split('.');
  let o = obj;
  for (const k of keys.slice(0, -1)) {
    if (o[k] == null || typeof o[k] !== 'object') o[k] = {};
    o = o[k];
  }
  o[keys[keys.length - 1]] = Array.isArray(value) ? value.slice() : value;
}

// Returns true when a rig value equals a preset value: numbers within PRESET_MATCH_TOLERANCE, arrays element by element, others exactly.
function sameValue(a, b) {
  if (Array.isArray(b)) return Array.isArray(a) && a.length === b.length && b.every((v, i) => sameValue(a[i], v));
  if (typeof b === 'number') return typeof a === 'number' && Math.abs(a - b) <= PRESET_MATCH_TOLERANCE * Math.max(1, Math.abs(b));
  return a === b;
}

// Returns true when every field of an entry matches the rig document.
export function presetMatches(rig, entry) {
  return Object.entries(entry.fields).every(([path, value]) => sameValue(getPath(rig, path), value));
}

// Returns the key of the first entry of a kind whose fields the rig document matches, or 'custom' when none does.
export function presetOf(rig, data, kind) {
  return presetEntries(data, kind).find((e) => presetMatches(rig, e))?.key ?? 'custom';
}

// Writes the fields of the entry with this key into the rig document and switches its section on (sensor.grain or sensor.noise); other fields are kept.
// Returns the document; an unknown key leaves it unchanged.
export function applyPreset(rig, data, kind, key) {
  const entry = presetEntries(data, kind).find((e) => e.key === key);
  if (!entry) return rig;
  for (const [path, value] of Object.entries(entry.fields)) setPath(rig, path, value);
  setPath(rig, `sensor.${kind}.enabled`, true);
  return rig;
}
