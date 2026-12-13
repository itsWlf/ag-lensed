// @ts-check
// Rig schema migrations: upgrades an older rig document to the current schema version.
// The function calls the Rust core (engine/lensed-core/src/migrate.rs) through the WebAssembly module of core/wasm.js, which has one step per version it upgrades from.
// A version exists for a change of what a stored value means; a field added with a default needs no step (docs/ARCHITECTURE.md, Schema version).
// Every migration step records itself in meta.migrations, so a migrated document shows what changed.
// Pure module, no DOM, no fetch.

import { wasm } from './wasm.js';

function isObject(x) {
  return x !== null && typeof x === 'object' && !Array.isArray(x);
}

// Upgrades `rig` to the current schema version (RIG_VERSION of core/rig.js), one version step at a time.
// Returns a new object and does not mutate the input; a rig already at the current version is returned as a copy with no migration notes added.
// The document crosses as JSON text, so the copy holds what JSON holds: a member that is undefined is left out.
// Throws when the document's version is newer than this build knows, since there is no way to downgrade a document to a version written before it existed.
export function migrateRig(rig) {
  if (!isObject(rig)) return rig;
  return JSON.parse(wasm().migrate_rig(JSON.stringify(rig)));
}
