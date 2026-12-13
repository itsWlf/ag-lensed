// Layer stack state for the viewport: solo and view only gain per row of the artifact registry, and the on or off of each row's effect, the rig section switch.
// An effect row's on or off is the rig's section switch (core/switches.js ROW_SWITCHES and rowOn), the same field the rig panel's section header shows, and setting it is an undoable rig edit (core/switches.js switchRow through app.edit).
// The plate has no section, so its row keeps an on or off of its own in the view.
// Each row has a solo flag (any number of rows may be soloed at once, which then hides everything not soloed) and a view only gain in stops.
// The ghosts row covers every ghost; single ghosts and their surface groups are enabled in the rig panel.
// Solo, gain, and the plate's on or off live here, in the view, saved to localStorage and in scenes (view.layers), and are never written to the rig: applyToRig(rig) returns a disposable clone with the solo and gain choices folded in.
// A scene's view.layers rows keep their solo and gain; their visible flag is read for the plate row only.
// The ghosts row's gain goes through rig.ghosts.overrides.
// Primary and ghosts have no rig field of their own to carry a view gain, so their row's gain scales the whole primary layer (primary plus bloom and halation) or every ghost's override gain.
// The plate's on, off, and gain are carried by the renderer's view gains (host/web/gpu/renderer.js setViewGains), since the plate is not part of the rig.
// This module holds only the state and the pure logic; the quick panel (panes/quickbar.js) is the only UI built on top of it.

import { prefs } from '../ui/dom.js';
import { panelRows } from '../gpu/artifacts/registry.js';
import { isWallGhostId } from '../../../core/ghosts.js';
import { rowOn, switchRow } from '../../../core/switches.js';

// Top level rows, in panel order, from the artifact registry (host/web/gpu/artifacts/registry.js); number keys 1 to 9 reach the first nine.
// kind "plate" has no rig field; "primary", "group" (ghosts), "artifact", "gain" (the sensor dust gain map), and "switch" (no gain) switch their rig switches (def.switches); "artifact" and "gain" scale the gain at gainPath.
// Each row also carries "panel", the rig panel group key its title opens (panes/quickbar.js), or "sources" for the plate row.
const ROWS = panelRows();

const STORE_KEY = 'layers';

function getPath(obj, path) {
  return path.split('.').reduce((o, k) => (o == null ? undefined : o[k]), obj);
}

// Sets a path, making the objects on the way that are missing.
function setPath(obj, path, value) {
  const keys = path.split('.');
  let o = obj;
  for (let i = 0; i < keys.length - 1; i++) {
    if (o[keys[i]] === undefined) o[keys[i]] = {};
    o = o[keys[i]];
  }
  o[keys[keys.length - 1]] = value;
}

function gainOf(stops) {
  return 2 ** stops;
}

// The view state of a row: solo and gain for every row, and visible for the plate row.
function rowState(key, saved) {
  const row = { solo: saved?.solo === true, gain: Number.isFinite(saved?.gain) ? saved.gain : 0 };
  if (key === 'plate') row.visible = saved?.visible !== false;
  return row;
}

// The saved state (localStorage, or the view.layers a scene wrote there); an effect row's visible flag is not read, since its section decides.
function loadState() {
  const saved = prefs.get(STORE_KEY, null);
  const rows = {};
  for (const r of ROWS) rows[r.key] = rowState(r.key, saved?.rows?.[r.key]);
  return { rows };
}

// Number keys 1 to 9 switch the first nine rows: the plate row's view switch, or an effect row's section; the viewport and the quick panel both pass their keydown events here.
// A key typed into a field, a key with Ctrl, Cmd, or Alt held, and a key an inner handler already took are left alone.
// Returns whether the key switched a row.
export function layerKey(e, layers) {
  if (e.defaultPrevented || e.ctrlKey || e.metaKey || e.altKey) return false;
  const n = Number(e.key);
  if (!(n >= 1 && n <= 9)) return false;
  const t = e.target;
  if (t instanceof HTMLInputElement || t instanceof HTMLSelectElement || t instanceof HTMLTextAreaElement) return false;
  e.preventDefault();
  layers.toggleVisible(n - 1);
  return true;
}

// Folds the gains of the rows (stops by row key) into a rig, in place: each gainPath the rig has, the sensor dust gain, and the ghosts row's gain into ghosts.overrides from ghosts (app.ghosts).
// A gain of 0 stops leaves the rig as it is; so does a row the rig has no gain field for, which takes its default when normalized.
export function foldGains(rig, gains, ghosts = []) {
  for (const def of ROWS) {
    const stops = gains[def.key] || 0;
    if (!def.gainPath || stops === 0) continue;
    const gain = getPath(rig, def.gainPath);
    if (typeof gain === 'number') setPath(rig, def.gainPath, gain * gainOf(stops));
  }
  const ghostStops = gains.ghosts || 0;
  if (ghostStops !== 0 && ghosts.length) {
    rig.ghosts = rig.ghosts || {};
    rig.ghosts.overrides = Object.fromEntries(ghosts.map((g) => [g.id, { enabled: g.enabled, gain: g.gain * (isWallGhostId(g.id) ? 1 : gainOf(ghostStops)), tint: g.tint.slice() }]));
  }
  return rig;
}

// Creates the layer stack state the quick panel (panes/quickbar.js) reads and writes.
// app is the shared app object; onChange is called whenever the state's effect on the render changes (a switch, a solo, a gain edit, or a rig change).
// Returns {rows, get(key), on(key), rowVisible(key), anySolo(), dimmed(key), setVisible(key, v), setOn(key, v), setRows(map), setSolo(key, v), setGain(key, v, final), inputOnly(), setInputOnly(v), toggleVisible(n), applyToRig(rig), renderGains(), renderRig(rig), renderDoc(doc), sceneState()}.
export function createLayerPanel(app, { onChange = () => {} } = {}) {
  const state = loadState();
  // The Input view: the plate alone at gain 1, the shot as it came in; a view toggle over the rows, never saved.
  let inputOnly = false;
  // The primarySource last seen, to catch the move to "relensed" and default the plate row on once, without fighting a later manual choice.
  let lastPrimarySource = app.rig?.render.primarySource;

  function save() {
    prefs.set(STORE_KEY, state);
  }

  function fire() {
    save();
    onChange();
    // The layer state is saved with a scene file, so a change counts as an unsaved change (app.js documentChanged).
    app.documentChanged?.();
  }

  function anySolo() {
    return Object.values(state.rows).some((r) => r.solo);
  }

  // Whether a row is on: the plate row's view switch, or the rig's section switch of an effect row.
  function on(key) {
    if (key === 'plate') return state.rows.plate.visible;
    return rowOn(app.rig, key);
  }

  // Effective visibility of a top row: in the Input view only the plate shows, when any row is soloed only soloed rows show, and otherwise the plate's view switch or every effect row (its section decides).
  function rowVisible(key) {
    if (inputOnly) return key === 'plate';
    const row = state.rows[key];
    if (anySolo()) return row.solo;
    return key === 'plate' ? row.visible : true;
  }

  // True when a row's effect is off: the rig has its section off, or no plate is loaded for the plate row.
  function dimmed(key) {
    if (key === 'plate') return !app.plate;
    return !rowOn(app.rig, key);
  }

  // Switches several rows in one rig edit, {key: on}; the plate row's entry sets its view switch.
  function setRows(map) {
    const effects = Object.entries(map).filter(([k]) => k !== 'plate');
    let viewChanged = false;
    if ('plate' in map && state.rows.plate.visible !== !!map.plate) {
      state.rows.plate.visible = !!map.plate;
      viewChanged = true;
    }
    if (effects.length) {
      const label = effects.length === 1 ? ROWS.find((d) => d.key === effects[0][0])?.switches[0] : null;
      app.edit((d) => {
        for (const [k, v] of effects) switchRow(d, k, !!v);
      }, label);
    }
    if (viewChanged) fire();
  }

  // Builds the rig the renderer sees: a disposable clone with the solo choices and the row gains folded in.
  // A row hidden by a solo or the Input view has its rig switches off in the clone; every other row keeps the rig's own switch.
  function applyToRig(rig) {
    const clone = structuredClone(rig);
    for (const def of ROWS) {
      if (def.key === 'plate' || rowVisible(def.key)) continue;
      for (const p of def.switches) setPath(clone, p, false);
    }
    for (const def of ROWS) {
      if (def.kind !== 'artifact' || !def.gainPath) continue;
      // A section the document leaves out (lens.barrel of a lens without one) takes its default gain when the clone is normalized.
      const gain = getPath(rig, def.gainPath);
      if (gain !== undefined) setPath(clone, def.gainPath, gain * gainOf(state.rows[def.key].gain));
    }
    // Sensor dust is a gain map: soloed on its own its row shows the map itself, and otherwise it multiplies what is shown.
    if (clone.sensor.dust) {
      const onlyDust = state.rows.dust.solo && Object.entries(state.rows).every(([k, r]) => k === 'dust' || !r.solo);
      if (onlyDust) clone.sensor.dust.display = 'map';
      // The map is shown as is, so the sensor response is left out while it is soloed.
      if (onlyDust) for (const k of ['olpf', 'mosaic', 'noise', 'grain', 'highlights']) clone.sensor[k].enabled = false;
      clone.sensor.dust.gain = rig.sensor.dust.gain * gainOf(state.rows.dust.gain);
    }
    // Each ghost keeps the rig's enabled value (rig panel, ghosts.overrides); the ghosts row scales every reflection ghost's gain, and the barrel row the wall paths through lens.barrel.gain.
    const overrides = {};
    for (const g of app.ghosts) {
      overrides[g.id] = {
        enabled: g.enabled,
        gain: g.gain * (isWallGhostId(g.id) ? 1 : gainOf(state.rows.ghosts.gain)),
        tint: g.tint.slice(),
      };
    }
    clone.ghosts.overrides = overrides;
    return clone;
  }

  // The row gains in stops by row key.
  function gains() {
    return Object.fromEntries(Object.entries(state.rows).map(([k, r]) => [k, r.gain]));
  }

  // The rig Render to file draws (host/web/export/jobs.js): a clone of a normalized rig with the row gains folded in, without the solo and the plate row.
  function renderRig(rig) {
    return foldGains(structuredClone(rig), gains(), app.ghosts || []);
  }

  // The rig document the native render draws: a copy of a document with the row gains folded in where it has the gain fields.
  function renderDoc(doc) {
    return foldGains(JSON.parse(JSON.stringify(doc)), gains(), app.ghosts || []);
  }

  // View gains for renderer.setViewGains: primary's row scales the whole primary layer, since it has no rig field of its own to scale upstream.
  // The ghosts row's gain is folded into each ghost's override above instead, so the ghost composite multiplier always stays 1.
  function renderGains() {
    return {
      primary: gainOf(state.rows.primary.gain),
      ghost: 1,
      plate: { on: rowVisible('plate'), gain: inputOnly ? 1 : gainOf(state.rows.plate.gain) },
    };
  }

  // The layer state a scene saves (view.layers): solo and gain per row, and visible, the plate's view switch or an effect row's section switch, which a host link reads.
  function sceneState() {
    const rows = {};
    for (const def of ROWS) rows[def.key] = { visible: on(def.key), solo: state.rows[def.key].solo, gain: state.rows[def.key].gain };
    return { rows };
  }

  // Number keys 1 to 9 switch a top row: the plate's view switch or the row's section.
  function toggleVisible(n) {
    const def = ROWS[n];
    if (!def) return;
    setRows({ [def.key]: !on(def.key) });
  }

  // A loaded scene writes its view layers to the saved state (app.js loadSceneDoc); this takes them up at once.
  app.reloadViewLayers = () => {
    state.rows = loadState().rows;
    fire();
  };

  app.on((kinds) => {
    if (!kinds.has('rig') && !kinds.has('plate') && !kinds.has('emitters')) return;
    const source = app.rig?.render.primarySource;
    // In relensed mode the plate layer holds the relensed plate, so the plate row is turned on the first time a rig moves to it.
    // A later manual choice is not fought: this only fires on the move into "relensed", not on every notification while it stays there.
    if (source === 'relensed' && lastPrimarySource !== 'relensed' && !state.rows.plate.visible) {
      state.rows.plate.visible = true;
      lastPrimarySource = source;
      save();
      onChange();
      return;
    }
    lastPrimarySource = source;
  });

  return {
    rows: ROWS,
    // A row's state: solo, gain, and visible, whether the row is on (on).
    get(key) {
      return { ...state.rows[key], visible: on(key) };
    },
    on,
    rowVisible,
    anySolo,
    dimmed,
    setVisible(key, v) {
      setRows({ [key]: v });
    },
    setOn(key, v) {
      setRows({ [key]: v });
    },
    setRows,
    setSolo(key, v) {
      state.rows[key].solo = v;
      fire();
    },
    // final is true at the end of a drag or wheel step; a non-final update (mid drag) is saved and reported but not coalesced into its own undo-like step, as the old gain scrub did.
    setGain(key, v, final = true) {
      state.rows[key].gain = v;
      if (final) fire();
      else {
        save();
        onChange();
      }
    },
    inputOnly: () => inputOnly,
    setInputOnly(v) {
      inputOnly = !!v;
      onChange();
    },
    toggleVisible,
    applyToRig,
    renderGains,
    renderRig,
    renderDoc,
    sceneState,
  };
}
