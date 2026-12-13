# Changelog

## 0.1.0

- Browser app on WebGPU with a Python sidecar for EXR, USD, video, and OpenColorIO.
- Desktop app in a Tauri 2 window with the native engine (Windows).
- Rust engine on wgpu, with a C ABI (`lensed.h`) and a command line renderer.
- OpenFX plugin, Nuke panel, and After Effects plugin.
- Layers: primary, ghosts, starburst, glare, bloom, halation, contamination, edge scatter, barrel reflections, sensor dust, sensor response, noise, grain, lens blur, and depth of field.
- STMaps of the lens distortion, monochrome and chromatic.
- Sources from the plate, from USD stages, and placed by hand, with tracking and flicker.
- Lens library: 29 patent and reference prescriptions, 55 flare lookalikes, and 187 patent examples.
