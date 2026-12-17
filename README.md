<p><img src="brand/lensed-mark.svg" alt="Lensed" width="96" height="96"></p>

# Lensed

![The Lensed app with a manual light source on a night photo](docs/media/app.jpg)

[Download Lensed](https://github.com/sethgjosephson/lensed/releases): the desktop app, the command line, and the OpenFX, Nuke, and After Effects plugins, ready to install.

As a compositor, Lensed is the application I've wanted for years. We spend so much time setting up heavy scripts with stacking convolves, transforms, grades, and blink just to mimic one lens, or we rely on sprites that need workarounds for luminance drive and tweaks every time the camera or animation changes. Even if you do make the perfect lens replication and store it as a gizmo, you need to create your own luminance sources if the plate's sources move off screen to capture proper edge flares and off camera effects. 3D lights work great in Optical Flares, but what if the source of your flare is a reflection, or a grid of lights, not a single source? I started working on the original version a few years ago, but took a long break after realizing I built the feature set before the physics were settled.

There are some other great projects out there that are based on [Hullin et al. 2011](https://doi.org/10.1145/2010324.1965003), but they are either limited to Nuke or not free. Lensed uses that paper as the base for ghost and starburst rendering, but has all of the features I wanted as someone who is curious about lens design, and as a visual effects artist. Features like: luminance-based light sources, USD scene support, barrel physics, and automatic source tracking to provide accurate off-camera lighting effects. There are many other features listed below. I am really looking forward to getting feedback from the community, and opening the floor to folks who want to build off of this repo.

Before diving into the rest of the readme, I want to give a huge thanks to Bill Claff for building the [PhotonsToPhotos Optical Bench](https://www.photonstophotos.net/GeneralTopics/Lenses/OpticalBench/OpticalBench.htm) and sharing it with the world. I've been playing with that site for years. It has the most complete collection of lens transcriptions I know of, and it's a powerful tool for anyone interested in optics. Many of the lenses in this release use his transcriptions, along with the adjustments he's made so their focal lengths trace correctly. Please go check out [his site](https://www.photonstophotos.net/), which goes far beyond lenses. My personal favorite is the [dynamic range chart](https://www.photonstophotos.net/Charts/PDR.htm).

A big shoutout to my partners at [Frame48](https://frame48.com), who have encouraged and helped me along the way.

I hope you enjoy Lensed as much as I do. Have fun!

Cheers,

Seth

## What it does

Lensed traces rays through every surface of a lens prescription and renders the light the lens adds to a shot as layers: ghosts, starburst, glare, bloom, halation, contamination, distortion, and the sensor response.

A video walkthrough of the app is on YouTube: [Lensed walkthrough](https://youtu.be/s-aDgbJr0do).

| | |
|---|---|
| ![A light source dragged across a night photo](docs/media/manual-source.gif) | ![Light reflected off the lens barrel](docs/media/barrel.gif) |
| Manual source on a plate | Barrel reflections |
| ![The lens library](docs/media/library.gif) | ![The source map with tracked car lights beside the viewport](docs/media/tracked-sources.gif) |
| Lens library | Tracked sources |
| ![A rendered plate before and after depth of field through the lens](docs/media/depth-of-field.gif) | ![String lights of a USD stage with and without occlusion by the stage's meshes](docs/media/usd-occlusion.gif) |
| Depth of field from one depth pass | USD lights hidden by the stage's geometry |
| ![A light moving across scratched and smudged glass](docs/media/contamination.gif) | |
| Scratches, smudges, and dust on the glass | |

## Hosts

| Host | Folder | What it does | Checked on |
|---|---|---|---|
| Browser app | `index.html`, `host/web/`, `serve.py` | Designs a rig, loads inputs, previews every layer, and renders EXRs on WebGPU, with a Python sidecar for EXR, USD, video, and OpenColorIO. | Chrome and Edge, Windows |
| Desktop app | `app/` | Runs the browser app in a Tauri 2 window and renders frames and the viewport with the native engine. | Windows, macOS arm64 |
| Command line | `engine/lensed-cli/` | Renders, packs, and times scene documents, and prints rim loss (`lensed render`, `pack`, `bench`, `rimloss`). | Windows (DirectX 12, Vulkan), macOS (Metal) |
| OpenFX plugin | `plugins/ofx/` | Draws the native engine in one filter effect, `org.lensed.lens`. | Nuke 17.1 and Natron 2.5 on Windows, Alchemist's host on macOS arm64 |
| Nuke panel | `plugins/nuke/` | Wraps the plugin in a Group with the app's quick panel controls and an Open in Lensed button that hands the frame to the app and takes the result back. | Nuke 17.1, Windows |
| After Effects plugin | `plugins/ae/` | Draws the native engine in one effect, `org.lensed.lens`, with the OpenFX plugin's settings. | After Effects 2026 on Windows, headless |

DaVinci Resolve loads the same OpenFX bundle, checked on its Color, Edit and Fusion pages.

## Engines

| Engine | Folder | Role |
|---|---|---|
| JavaScript core and WGSL kernels | `core/`, `kernels/` | Run in Node and the browser; the JavaScript modules call the Rust core through WebAssembly for the trace, the rig schema, glass, coatings, and color. |
| Rust engine | `engine/lensed-core`, `lensed-pack`, `lensed-gpu`, `lensed-session`, `lensed-ffi` | Holds the core, runs the same WGSL kernels on wgpu, and holds a host's scene in a session, with a C ABI (`lensed.h`) for the plugins. |

Layer sums and peaks of the Rust engine match the browser engine within 1e-4 relative on the gate scenes, with the exceptions listed in `engine/lensed-gpu/README.md` (Equivalence gate). `docs/TESTING.md` lists the equivalence and parity tests.

## Sources

| Mode | Lights come from |
|---|---|
| Plate | Pixels above a luminance threshold in the plate, extracted, sized, and tracked over frames. |
| 3D | The lights of a USD stage seen through its camera. In Nuke, the 3D scene on the node's Scene input. |
| Manual | One source placed by hand in the viewer. |

The meshes of a USD stage hide the lights they cover from the camera, except the meshes listed to ignore (`docs/INPUTS.md`, Occlusion). Fit to camera sets the sensor width to the stage camera's field of view, and each light lands on its position in the plate.

A source that leaves the frame keeps its flare until every ghost path is vignetted (`docs/EDGE.md`). Flicker gives each source a brightness gain per frame.

## Layers

| Layer | Model |
|---|---|
| Primary | The direct image of each source, or the relensed plate. |
| Ghosts | Every path with two reflections between surfaces, sensor reflections included, traced over a pupil ray grid with spectral coatings (single layer or multilayer stacks) and the iris shape. |
| Starburst | Fraunhofer diffraction of the iris, with the dust, scratches, and smudges on the front and rear elements in the pupil screen. |
| Glare | Veiling glare halo per source plus a uniform veil, and the scatter of smudges and haze on the glass. |
| Bloom, halation | Sensor charge spill and filter stack scatter; film base reflection into the red layer. |
| Dust | Sensor dust shadows that change with the f-number. |
| Response, noise, grain | Full well clipping and shoulder, photosite noise with an optional Bayer mosaic, and film grain, with presets from the published data of 11 camera sensors and 12 film stocks (`docs/schema/sensor.md`, Sensor presets). |
| Lens blur | Field dependent aberration blur of the plate from a PSF atlas. |
| Depth of field | A plate with a depth pass imaged through the lens with the defocus, occlusion, and bokeh of the prescription at the frame's focus and iris, with the color behind foreground edges filled in (`docs/schema/depthoffield.md`). |

Build and wear levels set the figure errors of the glass and the dust, scratches, smudges, and haze on it from one seed (`docs/schema/surfaces.md`). The barrel walls, the throat, and a lens hood reflect or cut light from sources outside the frame (`docs/schema/barrel.md`, `docs/schema/hood.md`). Each surface takes its own coating, or one preset coats the whole lens (`docs/schema/coatings.md`).

Each source lights the contamination (dust, scratches, smudges, haze) on the part of the glass its footprint covers. STMaps export the lens distortion in both directions, per wavelength when chromatic. `docs/ARTIFACTS.md` gives the status of each artifact.

## Inputs and outputs

| In | Out |
|---|---|
| OpenEXR (single and multi part, sequences), Radiance HDR, PNG, JPEG, and other OpenImageIO formats | One multi layer EXR per frame: beauty, each layer, and each ghost |
| USD stages: cameras and lights over time | STMaps, monochrome and chromatic |
| Video, read as a frame sequence | An sRGB PNG preview per frame |

The working spaces are linear Rec. 709, ACEScg, and ACES2065-1 (`docs/INPUTS.md`).

## Lens library

| Set | Files | Folder |
|---|---|---|
| Patent and reference prescriptions, 1893 to 2020 (Cooke, Dagor, Tessar, Sonnar, Speed Panchro, Summicron, Master Prime, Super Speed, Sirui and Cooke anamorphics, a fisheye, zooms) | 29 | `lenses/` |
| Flare lookalikes of 24 cinema lens sets, spherical and anamorphic | 55 | `lenses/lookalike/` |
| Worked examples of anamorphic and photographic lens patents | 187 | `lenses/patents/` |

Rigs are JSON documents (schema in `docs/schema/`). The app also opens pbrt lens files and Zemax prescriptions. `docs/LENSES.md` lists the source of each lens.
The photographic patent examples are converted from the transcriptions of the PhotonsToPhotos Optical Bench by Bill Claff.
The lookalike lenses are not made, endorsed, or licensed by the makers they name.

## Requirements

Rendering needs a GPU adapter: WebGPU in the browser app, and DirectX 12, Vulkan, or Metal through wgpu in the desktop app, the command line, and the plugins. There is no CPU renderer; without an adapter the engine reports an error and draws nothing. The browser app is checked in Chrome and Edge.

| GPU | Checked with |
|---|---|
| NVIDIA RTX A6000, NVIDIA GeForce RTX 3090 | the Nuke plugin, Windows |
| NVIDIA GeForce RTX 4080 SUPER | the desktop app, the command line, and the OpenFX and After Effects plugins outside Nuke, Windows |
| Apple silicon (Metal) | the desktop app, the command line, and the OpenFX bundle in Alchemist's host and DaVinci Resolve, macOS |

AMD and Intel GPUs have not been checked. `docs/RENDERING.md` lists measured frame times. The sidecar's Python packages are listed in `host/py/pyproject.toml`.

## Running

`python serve.py` from the repository root starts the dev server and the sidecar on port 8190 (`python serve.py <port>` for another port). Open `http://127.0.0.1:8190/` in Chrome or Edge.

## Building

Builds on Windows from a clone of the repository, in PowerShell or a Developer PowerShell for Visual Studio:

| Builds | Commands | Writes |
|---|---|---|
| Desktop app, run in place | `npm ci`, then `npm run dev`, in `app/` | a debug build that opens on the repository's own files |
| Desktop app installer | `python tools/stage_python.py` from the repository root, then `npm ci` and `npm run build` in `app/` | `app/src-tauri/target/release/bundle/nsis/lensed_<version>_x64-setup.exe` |
| Command line | `cargo build --release -p lensed-cli` in `engine/` | `engine/target/release/lensed.exe` |
| OpenFX plugin | `cargo build --release -p lensed-ffi` in `engine/`, then `cmake -S plugins/ofx -B plugins/ofx/build/cmake -G "NMake Makefiles" -DCMAKE_BUILD_TYPE=Release` and `cmake --build plugins/ofx/build/cmake` from the repository root | `plugins/ofx/build/cmake/lensed.ofx.bundle` |
| OpenFX plugin with its checks | `powershell -ExecutionPolicy Bypass -File plugins/ofx/test.ps1` from the repository root | the same bundle, checked against `lensed render` on the GPU |
| After Effects plugin | `powershell -ExecutionPolicy Bypass -File plugins/ae/build.ps1` from the repository root | `plugins/ae/build/lensed/` |

| A build needs | For |
|---|---|
| Rust (cargo) with the MSVC toolchain | every build |
| Visual Studio C++ build tools and the Windows SDK | every build; the OpenFX build runs in their environment (`vcvars64.bat`, which `test.ps1` loads itself) |
| Node.js with npm | the desktop app; `npm ci` fetches the Tauri command line of `app/package-lock.json` |
| CMake | the OpenFX plugin |
| Python and uv | `tools/stage_python.py`, which stages the installer's Python (`docs/APP.md`, npm scripts) |
| WebView2 | running the desktop app |

- The WebAssembly modules of `host/web/wasm/` and `host/web/engine/` are in the repository; `node tools/wasm.mjs build` writes them again after a change to the Rust engine.
- A development build of the app without `tools/stage_python.py` holds placeholders for the staged Python, and `tools/package.py` refuses to release it.

Installing a build:

| Host | Put |
|---|---|
| OpenFX hosts (Nuke, DaVinci Resolve, Natron) | `lensed.ofx.bundle` in `C:\Program Files\Common Files\OFX\Plugins`, or its folder on `OFX_PLUGIN_PATH` (`docs/PLUGINS.md`, Plugin folders) |
| Nuke panel | `plugins/nuke` and the folder that holds `lensed.ofx.bundle` on `NUKE_PATH`, and that folder on `OFX_PLUGIN_PATH` too (`docs/NUKE.md`) |
| After Effects | the `lensed` folder in `C:\Program Files\Adobe\Common\Plug-ins\7.0\MediaCore` |
| Command line | `lensed.exe` with `kernels/` beside it, or `LENSED_KERNELS` naming the `kernels/` folder; run from inside the repository it finds `kernels/` itself |

`docs/FARM.md` covers rendering on a render farm.

## Tests

| Suite | Command |
|---|---|
| Node tests, without the GPU suites | `LENSED_SKIP_GPU=1 node --test tests/` |
| Python tests | `uv run pytest` in `host/py` |
| Rust core and packer | `cargo test -p lensed-core -p lensed-pack` in `engine` |
| The batteries a change touches | `node tools/check.mjs --changed` |

`docs/TESTING.md` lists every suite, including the GPU tests.

## Layout

| Folder | Holds |
|---|---|
| `core/` | Tracer, ghost enumeration, coatings, sensor, contamination, tracking, flicker, rig and scene schema with migrations. |
| `kernels/` | WGSL compute and render kernels. |
| `host/web/` | Browser UI, WebGPU renderer, export jobs. |
| `host/py/` | Python sidecar: EXR, USD, video, OpenColorIO, source extraction. |
| `engine/` | Rust workspace: core, pack, gpu, ffi, cli. |
| `app/` | Tauri desktop shell. |
| `plugins/` | OpenFX plugin, Nuke panel, and After Effects plugin. |
| `lenses/` | Rig library. |
| `brand/` | Logo: the mark, a small mark for 32 pixels and under, the transparent app icon, and light and dark rounded icons. |
| `tests/` | Node tests, parity pages, fixtures. |
| `tools/` | Scene dumps, parity runner, smoke test, screenshots, gallery previews, barrel wall listing, Nuke panel data. |
| `docs/` | Reference documentation. |

## Documentation

| Document | Covers |
|---|---|
| `docs/ARCHITECTURE.md` | Units, frames, the schema version rule, and the index of the files below. |
| `docs/schema/` | Rig schema, one file per section. |
| `docs/MODULES.md` | Module APIs. |
| `docs/RENDERING.md` | Render stages, exports. |
| `docs/ENGINE.md` | Engine API. |
| `docs/ARTIFACTS.md` | Each lens artifact, its model, and its status. |
| `docs/INPUTS.md` | Input formats, color spaces, USD mapping. |
| `docs/SCENE.md` | Scene documents. |
| `docs/PACKS.md` | Lens folders, lens references, lens packs, and the pack commands. |
| `docs/TRACKING.md`, `docs/EDGE.md` | Source tracking, flare from sources outside the frame. |
| `docs/APP.md` | Desktop shell and native rendering. |
| `docs/PLUGINS.md` | C ABI, OpenFX plugin, host checks. |
| `docs/NUKE.md` | Nuke panel and the app link. |
| `docs/FARM.md` | Rendering on a render farm: the Nuke plugin and the command line on render nodes. |
| `docs/LENSES.md` | Lens library and the source of each lens. |
| `docs/TESTING.md` | Test suites and gates. |

Bug reports and questions go to the [issues page](https://github.com/sethgjosephson/lensed/issues). `CONTRIBUTING.md` lists what an issue holds.
In the desktop app, Help > Report a problem opens a new issue with the version, GPU, and diagnostics filled in. Installers are on the [Releases page](https://github.com/sethgjosephson/lensed/releases).

## License

Copyright 2026 Seth Josephson, Enrique De la Garza, and Jeff Hodges.

Lensed is licensed under the Apache License, Version 2.0. The full text is in `LICENSE`. The copyright notice and the sources of the bundled lens data are in `NOTICE`. The release files carry the licenses of the third party software they include in `THIRD_PARTY_NOTICES.txt`.

Contributions are welcome; `CONTRIBUTING.md` says how.

## Trademarks

Nuke is a trademark of The Foundry Visionmongers Ltd. DaVinci Resolve is a trademark of Blackmagic Design Pty. Ltd. After Effects is a trademark of Adobe Inc. Optical Flares is a product of Video Copilot. Lens and camera maker names and product names used in lens files and descriptions are trademarks of their owners and identify the lenses a prescription or lookalike refers to. Lensed is not affiliated with, endorsed by, or sponsored by any of them.

Other product and company names are trademarks of their respective owners.
