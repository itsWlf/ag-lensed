# plugins

Holds the compositor plugins of Lensed, built on the C ABI of `engine/lensed-ffi` (`engine/lensed-ffi/include/lensed.h`).

| Folder | Holds |
|---|---|
| `ofx/` | The OpenFX plugin for Nuke, DaVinci Resolve, and Natron. |
| `nuke/` | The Nuke panel around the plugin and the link to the app. |
| `ae/` | The After Effects plugin (`build.ps1` builds it into `ae/build/lensed`). |

| File in `ofx/` | Does |
|---|---|
| `src/lensed_ofx.cpp` | Implements the load, describe, instance, and entry actions of the image effect `org.lensed.lens`. |
| `src/lensed_ofx_params.cpp` | Defines the parameters and syncs them with the rig. |
| `src/lensed_ofx_render.cpp` | Implements the render action. |
| `src/lensed_ofx_overlay.cpp` | Draws the tracked sources in the viewer. |
| `src/lensed_ofx.h` | Declares what the four files share. |
| `src/lensed_fields.inc` | Holds the rig field tables written by `tools/nuke_panel_data.mjs`. |
| `third_party/openfx` | Holds the vendored OpenFX headers (BSD 3-Clause, `third_party/openfx/LICENSE`). |
| `testhost/` | Holds a minimal OpenFX host for the checks. |
| `CMakeLists.txt` | Builds the bundle and the test host. |
| `test.ps1`, `test.sh` | Build everything and run the C test and the test host against `lensed render`, on Windows and on macOS and Linux. |
| `alchemist/` | Holds the manifest and packaging script of the Alchemist extension archive. |
| `natron/` | Holds the script and fixtures of the Natron check. |

Build and check, from the repository root:

```
powershell -ExecutionPolicy Bypass -File plugins/ofx/test.ps1
bash plugins/ofx/test.sh
```

The bundle is written to `plugins/ofx/build/cmake/lensed.ofx.bundle`.

`docs/PLUGINS.md` describes the ABI, the parameters, the bundle, and the host checks. `docs/NUKE.md` describes the Nuke panel.
