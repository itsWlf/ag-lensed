# Emitters

Emitters are frame data, passed to a renderer alongside the rig.

```json
{"emitters": [{"dir": [0.1, 0.05, -0.99], "distanceMm": 1e9, "radiance": [12.0, 11.0, 9.5], "angularRadius": 0.002}]}
```

| Field | Does |
|---|---|
| `dir` | Gives the unit direction from the lens toward the emitter. |
| `distanceMm` | Gives the distance along `dir` from the first surface vertex. |
| `radiance` | Gives the linear RGB radiance, Rec. 709 by default (`render.colorspace`). |
| `angularRadius` | Gives half the apparent size in radians. |
| `spectrum` | Names the emitter's spectrum: `smooth` (default), `sodium`, `led`, `fluorescent`. |
| `inFrame`, `edge`, `hiddenFraction` | Set by extraction: the pinhole image of `dir` lies on the sensor, the component touches the plate edge. Renderers ignore them. |
| `trackId`, `velocity`, `carried`, `carriedFrames`, `whole` | Set by `core/track.js`. `velocity` is the angular velocity in radians per frame as a rotation vector, or null. Renderers read `trackId` alone, for flicker. |
| `lightPath`, `manualIndex` | Name a USD light or the manual source for the flicker key. |
| `flickerGain` | Set by the engine with `flicker` enabled: the gain it applied to the radiance. |

- A 3D scene's camera projects through its center, and emitters measured in a 3D scene (USD lights, a position pass) are moved from that center at the paraxial entrance pupil of the y z section to the vertex (`fromEntrancePupil` in `core/sources.js`, `from_entrance_pupil` in lensed-core): an emitter at distance d along dir from the pupil is at `d * dir + [0, 0, z]`, z the pupil's position behind the vertex.
- The extraction functions of the three engines (`emittersFromPositions`, `emitters_from_lights`, and their Python twins) return distances from the camera's center. The shift is applied once where emitters enter a renderer: in the browser to the sidecar's USD and position pass emitters (`host/web/io/sidecar.js`), and in the plugin ABI to its scene lights.

`spectrum` (`core/spectra.js`, lensed-core `spectra.rs`):

| Value | Spectrum |
|---|---|
| `smooth` | The smooth fit of `radiance` (`rgbToSpectrumWeights`). |
| `sodium` | Low pressure sodium: the Na I D2 and D1 lines at 588.995 and 589.592 nm, power 2 to 1 (NIST Atomic Spectra Database). |
| `led` | CIE illuminant LED-B3, a phosphor converted white LED (CIE 015:2018). |
| `fluorescent` | CIE illuminant F11, a narrow band triphosphor lamp (CIE 15:2004). |

- The lamp tables are at 5 nm from 380 to 780 nm, as transcribed in the colour-science dataset.
- A table or line is averaged over the band each wavelength sample stands for (the bands of `spectralRGBWeights`: edges at the midpoints between samples, the outer bands out to 360 and 830 nm; a line adds its power to the band that holds it) and scaled to give the traced color the luminance of `radiance`.
- A lamp spectrum traces to its own color. `radiance` sets its brightness, and the radiance cap takes the largest channel of the traced color.
- The layers built per emitter take the spectrum (`spectrumUnitPower`, `emitterLayerScale`, and `emitterLayerColor` in `core/spectra.js`; `spectrum_unit_power`, `emitter_layer_scale`, and `emitter_layer_color` in lensed-core). With `w_i` the preset's weights scaled to trace to a color of luminance 1 and `Y` the luminance of `radiance`:
  - The starburst pattern is the sum over samples of `w_i` times each sample's band pattern times its CIE weights (a texture per spectrum, its iris pattern and its field buckets alike), drawn at `Y` in every channel.
  - The glare halo and veil take `Y` times the sum over samples of `w_i` times the CIE weights.
  - The dust diffraction halo sums each sample's Airy pattern with `w_i` times its CIE weights (`lampRows` of `dustHaloKernel`), drawn at `Y`.
  - The smudge, haze, and scratch scatter takes component rows of its fractions times `w_i`, drawn at `Y`.
- A smooth emitter's layers are built for a flat spectrum and scaled by `radiance` per channel.
- The lens blur works on the plate and the sensor stage on the composited RGB. Neither takes a spectrum.
- A line is traced at the wavelength of the sample whose band holds it and takes that band's color. A sample with no power draws no mesh.
- At 9 samples the sodium lines are traced at 587.5 nm. On a 2x anamorphic 50mm with one source at 12 degrees, the starburst, glare, and ghosts of a white `sodium` source draw as (0.704, 0.296, 0) relative.
- The sources pane sets `spectrum` for the manual source (`spectrum` in the scene's `emitters.manual`). Extracted sources and USD lights are smooth.
