// @ts-check
// Energy bookkeeping between the layers a source is drawn into.
// The function calls the Rust core (engine/lensed-core/src/energy.rs) through the WebAssembly module of core/wasm.js.
// Pure module, no DOM, no fetch.

import { wasm } from './wasm.js';

// Returns the gain of the direct path for the disks the renderer draws for emitters: 1 less the share of the emitter's energy the starburst and the glare draw elsewhere.
// The starburst carries `starburst.gain` of the emitter's energy (at gain 1 the whole pattern), and the glare `glare.gain * (fraction + veil)` of it, each while its section is enabled, so what they draw leaves the disk and the total stays the emitter's energy.
// The plate is never scaled: a plate light already carries its own lens's scatter, and plate emitters draw no disk outside `render.primarySource` "emitters".
// Lens contamination is not counted here: its screen already takes the scattered and blocked light out of every traced path.
// The result is clamped at 0, so a starburst gain of 1 or more leaves no disk.
export function drawnPrimaryGain(rig) {
  const sb = rig.starburst;
  const gl = rig.glare;
  const sbOn = !!(sb && sb.enabled);
  const glOn = !!(gl && gl.enabled);
  return wasm().energy_drawn_primary_gain(sbOn, sbOn ? sb.gain : 0, glOn, glOn ? gl.gain : 0, glOn ? gl.fraction : 0, glOn ? gl.veil : 0);
}
