# Architecture

Lensed simulates a lens assembly and renders its primary image (distortion, chromatic aberration, vignetting) and its stray light (ghost reflections, starburst).

| Part | Does |
|---|---|
| `core/` | Holds the JS modules of the engine, which run in Node and in the browser and call the Rust core through WebAssembly (`core/wasm.js`) for the trace, the rig schema, glass, coatings, and color. |
| `kernels/` | Holds the WGSL shaders, which implement the same trace as `core/trace.js`. |
| `host/web/` | Runs the designer in the browser: UI, WebGPU renderer, file handling. |
| `serve.py`, `host/py/` | Serve the app and read and write EXR and USD files. |
| `engine/` | Holds the native engine: `lensed-core`, `lensed-pack`, `lensed-gpu`, `lensed-session`, `lensed-ffi`, `lensed-cli`, and `lensed-wasm`, the WebAssembly module of the first two. |
| `plugins/` | Holds the Nuke and OpenFX hosts (`docs/PLUGINS.md`). |
| `app/` | Holds the desktop app (`docs/APP.md`). |

- `core/` and `kernels/` import nothing from a host.
- A rig is a JSON document that describes the lens, iris, sensor, camera mapping, source extraction, ghosts, and render settings. Every setting lives in the rig. The designer edits rigs and every renderer consumes them.
- A plate or scene is reduced to a list of emitters (direction, radiance, angular size) before anything is traced.

Sources: Hullin, Eisemann, Seidel, Lee, "Physically-Based Real-Time Lens Flare Rendering", SIGGRAPH 2011. Lee and Eisemann, "Practical Real-Time Lens-Flare Rendering", EGSR 2013. Lens prescriptions from the pbrt-v4 scenes repository (`lenses/`).

## Contents

This file holds the conventions and the schema version rule. A reference that names a section without a file is to the section of that name in one of the files below.

| File | Sections |
|---|---|
| `docs/schema/meta.md` | `meta`, Tag schema (meta.tags) |
| `docs/schema/surfaces.md` | `lens.surfaces` |
| `docs/schema/motion.md` | `lens.zoom`, `lens.focus` |
| `docs/schema/animation.md` | `animation` |
| `docs/schema/walls.md` | `lens.walls`, Wall surface, Facet cells |
| `docs/schema/barrel.md` | `lens.barrel`, `lens.barrel.throat`, `lens.barrel presets` |
| `docs/schema/hood.md` | `lens.hood` |
| `docs/schema/edgefinish.md` | Edge finish and edgeScatter |
| `docs/schema/glass.md` | Glass |
| `docs/schema/coatings.md` | Coatings |
| `docs/schema/iris.md` | `iris` |
| `docs/schema/sensor.md` | `sensor`, `lens.squeeze` |
| `docs/schema/camera.md` | `camera` |
| `docs/schema/sources.md` | `sources` |
| `docs/schema/ghosts.md` | `ghosts` |
| `docs/schema/starburst.md` | `starburst` |
| `docs/schema/glare.md` | `glare` |
| `docs/schema/lensblur.md` | `lensBlur` |
| `docs/schema/depthoffield.md` | `depthOfField` |
| `docs/schema/contamination.md` | `contamination`, `contamination presets` |
| `docs/schema/flicker.md` | `flicker` |
| `docs/schema/render.md` | `render` |
| `docs/schema/emitters.md` | Emitters |
| `docs/MODULES.md` | Module APIs (`core/`, `kernels/`, `host/web/`, `serve.py` and `host/py/`), WebAssembly module, Tests |
| `docs/RENDERING.md` | Rendering model, Render stages and caching (Rim loss ledger, Cost labels, Draft quality, Sequence playback), Stage order and the layer cache, GPU memory (Budget, Memory model, Cuts, Resident set, Pacing), Highlight rolloff, STMaps, Exports |

## Frames, units, signs

- Length in millimeters. Wavelength in nanometers. Angles in radians in code, degrees only in UI.
- **Lens frame:** right handed, with the optical axis along z and light from the scene traveling toward +z. The first surface vertex sits at z = 0 and the sensor at positive z behind the last surface.
- **Camera frame** follows USD and Maya: camera looks down -z, +y up, +x right. The lens frame coincides with the camera frame. Scene points have negative z. `camera.sceneUnitToMm` converts scene units to millimeters (10 for centimeters, 1000 for meters).
- **Surface radius sign:** positive when the center of curvature is at larger z than the vertex (toward the sensor). Zero is flat. This matches pbrt and standard optics tables.
- **Surface order:** scene side first, sensor side last. `vertexZ` of surface k is the sum of thicknesses of surfaces 0..k-1. `thickness` is the distance to the next surface's vertex. The glass named on a surface is the medium after that surface (between it and the next).
- **Sensor to pixel:** the physical image is inverted, and output pixels are flipped back to the plate orientation. For a sensor point (x, y) in mm: `col = (0.5 - x / sensor.width) * cols`, `row = (0.5 + y / sensor.height) * rows`. Row 0 is the top.
- **Pupil coordinates:** (u, v) in [-1, 1] on the entrance pupil disk, u along +x, v along +y. The iris texture is sampled at the stop surface with the same convention.
- **Emitter direction:** unit vector in the lens frame pointing from the lens toward the emitter. A source straight ahead is (0, 0, -1).

## Kernel arithmetic

- Every product added to another value on the way to a traced position, direction, stop UV, or relRadius, in the trace and in `ghost_grid.wgsl`, is an `fma` call, and dot products, lengths, and normalization are written out with it (`dot3`, `dot2`, `length2`, `normalize3`, `along3`, `along2`). A compiler fuses a multiply into the add after it or not, per expression, and the builtins and plain sums round differently on Vulkan and DirectX 12 (`engine/lensed-gpu/tests/backends.rs`). The browser fuses nothing that is not an `fma` call and keeps the order of every sum, so a sum of a ray value and two surface values sums the surface values first (the sphere normal's center of curvature), and the grid coordinates go through `opaque`, which hides their expression from the native compilers; `ghost_quads.wgsl` writes the cell areas and the extended draw's geometry the same way.

## Rig schema (version 1)

- `lensed` is the integer schema version, 1.
- `core/migrate.js` `migrateRig(rig)` upgrades an older document one version at a time and records each change in `meta.migrations`.
- `normalizeRig` migrates a document before it validates it.
- `validateRig` checks a document as given, without migrating it, and rejects a `lensed` newer than the build's with a message naming the version.
- `tests/fixtures/rigs/` holds one rig per schema state. `tests/migrate.test.js` checks that each migrates and round trips through JSON, and checks every rig under `lenses/`.

### Schema version

The rule covers rig and scene documents, in `core/` and in `engine/lensed-core`.

| Change | `lensed` | Goes in |
|---|---|---|
| A field or a section is added with a default. | Stays. | `defaultRig()` and `validateRig`, with `default_rig_value` and `validate_rig` of `rig.rs`. |
| A stored value changes meaning: its unit, its reference, its name, an option's name, or its removal. | Rises by 1. | A step in `core/migrate.js` and in `migrate.rs`, keyed by the version it upgrades from. |

- A document without an added field takes the field's default.
- A migration step converts the older value, or resets it to the default when it cannot be converted, and adds one line per change to `meta.migrations`.
- A build refuses a document whose `lensed` is above its own `RIG_VERSION`.
- `withWrittenBy(doc, host)` (`core/rig.js`, `with_written_by` in `rig.rs`) returns the document with `meta.writtenBy` set to `"<host> <version>"`. A scene's inline rig takes it too.
- The version is `LENSED_VERSION` of `core/version.js`, the version of every package in the repository (`tests/version.test.js`).
- `validateRig` and `validateScene` return `warnings` beside `errors`: one `"<path>: unknown field"` per field the build does not name, then `"meta.writtenBy: written by <writer>"` when the document has an unknown field and records its writer.
- An unknown field is not an error. `normalizeRig` and `normalizeScene` pass it through unchanged.
- The check does not look inside `meta`, a `glass`, a `coating`, a scene's `link`, `emitters.track`, `view.layers`, or `output`.
- A host reports the warnings of the normalized document, so a field that migration removes is not one.

| Writer | `meta.writtenBy` host | Writes |
|---|---|---|
| The app (`host/web/app.js`, `host/web/export/exr.js`) | `lensed-app` | Scene files and lens presets (Save, Save As, Save Lens, Save Lens As), the return file of a host link, and the `lensed:rig` attribute of an exported EXR. |
| The Nuke plugin (`plugins/nuke/lensed_link.py`) | `lensed-nuke` | The link file and the rig file of a lens edited in the app. |
| The After Effects plugin (`plugins/ae/src/link.rs`) | `lensed-ae` | The link file and the rig file of a lens edited in the app. |

| Reader | Reports warnings |
|---|---|
| The app | At the end of the status line that names the opened rig, lens, scene, or link. |
| `lensed-cli` | One line per warning on stderr, `lensed: warning: <file>: <warning>`, for `--rig`, `--scene`, and the rig file a scene names. |
| The After Effects plugin | One line in the `LENSED_AE_LOG` file when the rig file changes. |

```json
{
  "lensed": 1,
  "name": "Double Gauss 50mm",
  "meta": {"source": "pbrt-v4 scenes repository, lenses/dgauss.50mm.dat", "type": "Double Gauss",
           "nominalEflMm": 50, "nominalFNumber": 2, "format": "35 mm full frame (36 x 24 mm)", "notes": ""},
  "lens": {
    "surfaces": [
      {"type": "sphere", "radius": 29.475, "thickness": 3.76, "glass": "N-SK16", "semiDiameter": 12.5,
       "coating": {"type": "quarterwave", "n": 1.38, "lambda": 550}},
      {"type": "stop", "radius": 0, "thickness": 5.0, "glass": "air", "semiDiameter": 9.0}
    ]
  },
  "iris": {"blades": 8, "fNumber": 2.8, "rotation": 0, "roundness": 0.1, "faceReflectance": 0, "barrelRadius": "auto"},
  "sensor": {"width": 36, "height": 24, "cols": 1920, "rows": 1280, "z": "auto", "focusDistanceMm": 1e9,
             "reflectance": 0.04,
             "irCut": {"enabled": false, "edgeNm": 650, "widthNm": 10, "reflectance": 0.9},
             "stack": [], "activeArea": {"enabled": false, "widthMm": null, "heightMm": null, "offsetXMm": 0, "offsetYMm": 0},
             "bloom": {"enabled": true, "gain": 0.02, "radiusPx": 3, "threshold": 1.0, "tailFraction": 0.3, "tailExponent": 3},
             "halation": {"enabled": false, "gain": 0.01, "radiusPx": 12, "tint": [1, 0.25, 0.1]},
             "photosite": {"fullWellElectrons": 30000, "electronsPerUnit": 2000},
             "olpf": {"enabled": false, "spacingPx": 1},
             "mosaic": {"enabled": false, "pattern": "rggb", "demosaic": "malvar"},
             "noise": {"enabled": false, "gain": 1, "seed": 0, "shot": true, "readElectrons": 3, "rowElectrons": 0, "columnElectrons": 0, "prnu": 0},
             "grain": {"enabled": false, "gain": 1, "seed": 0, "radiusUm": [0.12, 0.1, 0.16], "gamma": 0.6, "fogDensity": 0.1, "toe": 0.01},
             "highlights": {"enabled": false, "clip": true, "desaturation": 1, "desaturationStart": 0.8, "shoulder": false, "shoulderStart": 4, "shoulderWhite": 16},
             "dust": {"enabled": false, "gain": 1, "level": 600, "minSizeUm": 30, "distanceMm": 1, "seed": 1, "texture": "", "display": "apply"}},
  "camera": {"sceneUnitToMm": 10, "fit": "camera"},
  "sources": {"mode": "luminance", "threshold": 1.0, "gain": 1, "minPixels": 2, "maxEmitters": 512, "assumedDistanceMm": 1e9, "overscan": 0.5, "plateSqueeze": "desqueezed",
              "track": {"enabled": false, "matchRadiusDeg": 1.0, "maxCarryFrames": 240, "fadeStartFrames": 240, "damping": 0, "cameraMotion": true, "motionSearchDeg": 15, "backward": true},
              "usd": {"path": "", "camera": null, "lights": {}, "includeDome": false, "frame": null}},
  "ghosts": {"maxReflections": 2, "minEnergy": 1e-5, "cullPeakFraction": 0.9, "gridSize": 128, "culledGridSize": 8, "cullFadeStops": 1, "cellPixels": 1, "edgeDiffraction": true,
             "overrides": {"3-7": {"enabled": true, "gain": 1.0, "tint": [1, 1, 1]}}},
  "starburst": {"enabled": true, "gain": 0.1, "size": 1, "falloff": 5.3, "fieldDependent": false},
  "glare": {"enabled": true, "gain": 1.0, "fraction": 0.002, "exponent": 2.5, "thetaZero": 0.05, "veil": 0.00025},
  "lensBlur": {"enabled": false, "mix": 1, "fieldSamples": [9, 7], "pupilSamples": 64, "maxRadiusPx": 16, "diffraction": true, "edge": "repeat"},
  "depthOfField": {"enabled": false, "quality": "medium", "mode": "draft", "bandPx": 1, "nodePx": 256, "pupilSamples": 64, "maxConvRadiusPx": 64, "exactThreshold": 4, "exactBlurPx": 1, "plateOverscan": 0, "extendEdges": true, "plateFocalMm": 0, "fill": false, "compensateVignetting": false, "compensateDistortion": false, "useDepth": true, "flatDepthMm": 3000},
  "edgeScatter": {"enabled": true, "gain": 1, "pupilSamples": 64, "maxSamples": 4096, "splatPixels": 2, "neighbors": 16},
  "contamination": {"enabled": true, "minValue": 1e-5, "gain": 1,
                    "front": {"dust": {"enabled": false, "level": 2000, "minSizeUm": 50, "seed": 1, "texture": ""},
                              "scratches": {"enabled": false, "count": 60, "lengthMm": 15, "widthUm": 4, "widthVariation": 0.4, "angle": 30, "angleSpread": 8, "arcRadiusMm": 150, "strength": 0.8, "seed": 2, "texture": ""},
                              "smudge": {"enabled": false, "radiusMm": 12, "thicknessNm": 400, "rmsNm": 60, "streakWidthUm": 8, "streakLengthUm": 400, "wipeAngle": 0, "wipeRadiusMm": 15, "tailExponent": 2,
                                         "ridgeCount": 40, "ridgeThicknessNm": 300, "ridgeWidthUm": 30, "index": 1.48, "seed": 3, "texture": ""},
                              "haze": {"enabled": false, "rmsNm": 10, "correlationUm": 2, "index": 1.5, "texture": ""}},
                    "rear": {"...": "the same fields, seeds 11, 12, 13"}},
  "flicker": {"enabled": false, "fps": 24, "shutterAngle": 180, "seed": 0, "variation": 1,
              "mains": {"amount": 0, "lineHz": 60}, "organic": {"amount": 0, "speedHz": 2}, "twinkle": {"amount": 0, "speedHz": 10}},
  "render": {"wavelengths": 9, "exposure": 0, "primary": true, "ghosts": true, "ghostScale": 0.25, "patternScale": 1, "primarySource": "none", "colorspace": "rec709", "flareTint": {"enabled": false, "color": [1, 1, 1]},
             "waveImage": false, "flareOutput": 1, "plateEffectsOutput": 1, "outputFilter": "hermite"}
}
```

Defaults are those of `defaultRig()` in `core/rig.js`. Ranges are those `validateRig` checks.
