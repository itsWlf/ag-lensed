# Changelog

## 0.1.1

### Fixed

- The Open button of the desktop app opens files by their path, so macOS no longer converts an EXR to a PNG.
- A failed native frame is drawn again before the viewport switches to the browser engine, and an error of the depth of field keeps the native viewport on.
- After Effects 2025 no longer stops responding when it renders two frames of the effect at once.
- Open in Lensed in the After Effects plugin sends the frame at the current time with its depth layer. It sent no depth, and could send another frame or none.
- A focus, scene unit, or plate squeeze changed in the app comes back to the After Effects controls.
- A frame After Effects stops early no longer shows a No depth layer warning.
- A change made while depth of field sets up a frame stops that frame, and a blur too wide to draw is reported at once. A wrong depth unit could hold the viewport for minutes.
- A plate opened while the app starts keeps its frame size, and sources read from a plate that was closed meanwhile are left out.
- About shows the version.
- Track sources in the OpenFX plugin reads only the frames a source can be carried over, so a still or an adjustment clip in DaVinci Resolve no longer hangs.
- On macOS the Python sidecar ends when the app is force quit or crashes.
- The plugins, the app, and `lensed render` open Vulkan alone on Windows, and DirectX 12 only where no adapter has Vulkan. After Effects could crash when DirectX 12 was opened beside it.
- The plugins, the app, and `lensed render` no longer open an OpenGL context unless `LENSED_BACKEND` names `gl`.
- A Raw depth checkbox in the After Effects plugin reads the depth layer's values without undoing the curve of Colorspace.
- The Nuke release file holds every module of the panel.
- The OpenFX plugin places the manual source and Focus point in hosts that return float defaults, such as DaVinci Resolve.
- The sensor response of a plugin render follows the view exposure.
- The app's PNG preview shows the sensor response of the light at `render.exposure`.
- Depth channels written by Blender and other renderers are recognized.
- The native viewport stays on when a depth layer fails to read.
- The packaged app writes its project folder (uploaded plates, imported video) and relative outputs to a folder of the user instead of its install folder (`docs/APP.md`, User folders).
- Release builds carry no absolute path of the build machine.
- The Windows installer replaces the Python folder of an earlier install as a whole.
- The macOS OpenFX bundle carries an Info.plist and a signature over its resources.
- The Linux OpenFX plugin links no OpenGL library, carries its own C++ runtime, exports only the OpenFX entry points and the Lensed functions, and is stripped in the release files.

### Added

- A dropdown of the file's channels for the depth channel (Sources, Depth layers).
- A coating measured as a reflectance table against wavelength.
- Help > Report a problem and Help > Copy diagnostics in the desktop app.
- A log file in release builds of the desktop app, and a notice after a run that ended unexpectedly.

## 0.1.0

- Browser app on WebGPU with a Python sidecar for EXR, USD, video, and OpenColorIO.
- Desktop app in a Tauri 2 window with the native engine (Windows).
- Rust engine on wgpu, with a C ABI (`lensed.h`) and a command line renderer.
- OpenFX plugin, Nuke panel, and After Effects plugin.
- Layers: primary, ghosts, starburst, glare, bloom, halation, contamination, edge scatter, barrel reflections, sensor dust, sensor response, noise, grain, lens blur, and depth of field.
- STMaps of the lens distortion, monochrome and chromatic.
- Sources from the plate, from USD stages, and placed by hand, with tracking and flicker.
- Lens library: 29 patent and reference prescriptions, 55 flare lookalikes, and 187 patent examples.
