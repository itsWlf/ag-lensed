# flicker

Multiplies each emitter's radiance by a brightness gain per source and frame. `engine/lensed-core/src/flicker.rs`.

| Field | Default | Range or values | Does |
|---|---|---|---|
| `enabled` | false | boolean | Switches flicker on. |
| `fps` | 24 | > 0 | Sets the frame rate of the exposure windows. |
| `shutterAngle` | 180 | (0, 360], degrees | Sets the exposure time T = `shutterAngle` / 360 / `fps`. |
| `seed` | 0 | integer in [0, 2^32 - 1] | Seeds every phase and frequency jitter. |
| `variation` | 1 | [0, 1] | Sets how far sources differ from each other. 0 makes every source flicker the same. |
| `mains.amount` | 0 | [0, 1] | Sets the depth d of the mains pulse. |
| `mains.lineHz` | 60 | 50, 60 | Sets the line frequency f. |
| `organic.amount` | 0 | [0, 1] | Sets the depth of the slow noise. |
| `organic.speedHz` | 2 | > 0 | Sets the base frequency of the slow noise. |
| `twinkle.amount` | 0 | [0, 1] | Sets the depth of the fast noise. |
| `twinkle.speedHz` | 10 | > 0 | Sets the base frequency of the fast noise. |

- The gain multiplies each emitter's radiance before anything is drawn. The primary image, ghosts, starburst, glare, contamination patterns, and halation of a source follow it, and `ghosts.minEnergy` culls on the flickered radiance. A plate source's radiance cap (its plate peak) takes the same gain.
- The loaded plate is not changed, and the bloom of the plate does not follow the gain.
- The gain of frame n is the product of three factors, each the mean of its waveform over the exposure window [t_n, t_n + T], with t_n = n / `fps`.
- n is the frame number that also seeds the sensor noise and grain (`setScene` frame, `lensed_scene_set_frame`).
- The source button of the Flicker section in the Sources tab copies the loaded sequence's frame rate into `fps`.
- `mains`: the waveform is `w(t) = (1 - d + d abs(sin(2 pi f t + 2 pi p))) / (1 - d + 2 d / pi)`, with mean 1. Its percent flicker `100 (max - min) / (max + min)` (IES Lighting Handbook, 10th ed., 2011; IEEE Std 1789-2015) is `100 d / (2 - d)`.
- The mean of `mains` over the shutter is taken in closed form from the antiderivative of abs(sin), `F(k pi + r) = 2 k + 1 - cos(r)` for r in [0, pi).
- A shutter that holds a whole number of pulses (`2 f T` an integer, such as 144 degrees at 24 fps under 60 Hz) gives 1 in every frame. At 24 fps under 60 Hz each source keeps a constant gain. 23.976 fps under 60 Hz beats with a period of 200 frames. 24 fps under 50 Hz repeats every 6 frames.
- `organic` and `twinkle`: the factor is `1 + amount N`, with N the sum over k = 0 to 3 of `2^-k sin(2 pi g_k t + 2 pi p_k)` divided by 1.875, and `g_k = speedHz 2^k (0.8 + 0.4 j_k)`. The factor stays in [1 - amount, 1 + amount] and has time mean 1.
- The mean of each sine over the shutter is `sin(2 pi g (t_n + T / 2) + 2 pi p) sin(pi g T) / (pi g T)`.
- `organic` stands for fire, candles, and failing bulbs, `twinkle` for distant point lights seen through turbulent air. Stellar intensity scintillation varies on time scales of milliseconds and its amplitude falls with the telescope aperture (Dravins, Lindegren, Mezey, Young 1997, PASP 109, 173).
- No waveform is fitted to measured lamp output.
- Every random number u in [0, 1) is the lowbias32 hash (Wellons, "Hash function prospector", 2018) of the seed, a stream, and a slot, over 2^32. The stream is the 32 bit FNV-1a hash of the source key's UTF-8 bytes, or of the empty string for the stream every source shares.
- A phase is `p = u_common + variation u_source` and a frequency jitter `j = u_common + variation (u_source - u_common)`.
- Flicker is applied in `engine/lensed-pack/src/pack.rs` (`trace_with` and `stages_with`, with the scene's frame). In the page, `renderLayers` with a frame number and a playback capture pack the scene at that frame (`host/web/gpu/wasmEngine.js`).
- While enabled, the section joins the playback cache keys of the primary, ghost, starburst, and glare stages.

| Slot | Random number |
|---|---|
| 0 | mains phase |
| 16 + k, 24 + k | organic jitters and phases |
| 32 + k, 40 + k | twinkle jitters and phases |

| Source | Key |
|---|---|
| Tracked source (`sources.track`, `docs/TRACKING.md`) | `track:<trackId>` |
| USD light (`docs/INPUTS.md`) | `light:<lightPath>` |
| Manual source | `manual:<index>`, its index in a scene's `emitters.manual` |
| Any other | `emitter:<index>`, its position in the emitter list |

In the native engine, `lensed_scene_extract_emitters` with tracking keys its sources by track, and emitters set with `lensed_scene_set_emitters` by position.
