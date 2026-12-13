// The condition controls of a lens (core/conditionpresets.js): a build quality menu, a wear level menu, and one seed for both.
// The rig panel's Condition group (key imperfections) and the quick panel each make a set; both edit the same rig fields through app.edit, and each set's refresh() reads them back.
// Build writes the figures and the rim finish, wear the contamination's dust, marks, smear, and film; each menu reads custom when its fields match no level.

import { select } from '../ui/dom.js';
import { scrub } from '../ui/scrub.js';
import { BUILD_PRESETS, WEAR_PRESETS, CONDITION_SEED_MAX, applyBuild, buildOf, applyWear, wearOf, conditionSeed, reseedCondition } from '../../../core/conditionpresets.js';

// The seed while the rig carries none (no figure and no front dust), per app, so a level chosen next in either panel takes the seed last set.
const unsetSeeds = new WeakMap();

// The condition seed of the app's rig document, or the one last set while the document carries none.
function seedOf(app) {
  return conditionSeed(app.doc) ?? unsetSeeds.get(app) ?? 1;
}

// Where choosing custom in each menu goes: the rig panel group (app.focusRigGroup, ui/layout.js openGroup) and its options.
// Build opens the Condition group's Advanced table of figures, wear the Contamination group with its fields.
export const CUSTOM_TARGETS = {
  build: ['imperfections', { expand: 'details.figure-list', focus: 'details.figure-list input' }],
  wear: ['contamination', {}],
};

// Makes the three controls for an app; docs names their doc keys, {build, wear, seed}.
// Choosing custom in a menu changes nothing in the rig: it opens the rig panel at the fields the menu sets (CUSTOM_TARGETS), and the menu goes back to the level the rig's fields match.
// Returns {build, wear, seed, refresh()}: the two menus and the seed field's element.
export function conditionControls(app, docs = { build: 'rig.condition.build', wear: 'rig.condition.wear', seed: 'rig.condition.seed' }) {
  const menu = (presets, read, write, docKey, path, custom) => {
    const value = () => read(app.doc, seedOf(app));
    const show = () => {
      el.value = value();
      el.title = presets[value()]?.note || 'Values set by hand';
    };
    const el = select([...Object.entries(presets).map(([k, p]) => [k, p.label]), ['custom', 'custom']], value(), (v) => {
      if (v === 'custom') {
        app.focusRigGroup?.(...custom);
        show();
        return;
      }
      app.edit((d) => write(d, v, seedOf(app)), path);
    }, { doc: docKey });
    // The menu's tooltip is the note of the level it shows, a live message that replaces its doc text.
    const refresh = () => {
      if (document.activeElement !== el) el.value = value();
      el.title = presets[value()]?.note || 'Values set by hand';
    };
    return { el, refresh };
  };
  const build = menu(BUILD_PRESETS, buildOf, applyBuild, docs.build, 'lens.surfaces.figure', CUSTOM_TARGETS.build);
  const wear = menu(WEAR_PRESETS, wearOf, applyWear, docs.wear, 'contamination', CUSTOM_TARGETS.wear);
  const seed = scrub({
    value: seedOf(app), integer: true, step: 0.1, min: 0, max: CONDITION_SEED_MAX, doc: docs.seed,
    onChange: (v, final) => {
      unsetSeeds.set(app, v);
      const applied = app.edit((d) => reseedCondition(d, v), 'condition.seed');
      if (final) seed.el.blur();
      return applied;
    },
  });
  const refresh = () => {
    if (!app.doc) return;
    build.refresh();
    wear.refresh();
    seed.set(seedOf(app));
  };
  refresh();
  return { build: build.el, wear: wear.el, seed: seed.el, refresh };
}
