# Contributing

Bug reports, lens files, fixes, and new features are welcome as [issues](https://github.com/sethgjosephson/lensed/issues) and pull requests on the GitHub repository.

## Reporting an issue

An issue says what was done, what happened, and what was expected, with:

| Item | Where to find it |
|---|---|
| The build | Help > About in the desktop app, or the commit of a clone (`git rev-parse HEAD`) |
| The host and its version | the app, Nuke, DaVinci Resolve, Natron, After Effects, or `lensed render` |
| The operating system, GPU, and driver version | Help > Copy diagnostics in the desktop app, which Help > Report a problem fills into a new issue |
| The lens | its name in the library, or the rig file |
| The scene | a scene file saved from the app (`docs/SCENE.md`), or the steps in the host |
| Logs | `lensed.log` and `sidecar.log` in `%LOCALAPPDATA%\com.lensed.app\logs` for the app (`docs/APP.md`, Log); the file `LENSED_OFX_LOG` names for the OpenFX plugin (`docs/PLUGINS.md`); the file `LENSED_AE_LOG` names for the After Effects plugin |

Attach a frame or a crop that shows the problem. Plates and lens files attached to an issue are public.

## Before a pull request

- Run `node tools/check.mjs --changed`. It runs the test batteries the change touches (`docs/TESTING.md`).
- Turn on the pre-commit hook with `git config core.hooksPath tools/hooks`.
- Read the conventions in `docs/ARCHITECTURE.md`: units, frames, and the rig document as the one place a setting lives.
- A physics change lands in the Rust engine, in the JavaScript modules of `core/` that do not call it through WebAssembly, and in the WGSL kernels together, with the parity tests run.
- A change to how a frame looks updates the references in `tests/look/` (`node tools/lookcheck.mjs --update`), and the pull request says why the look changed.

## Lens files

- A new lens names its source in `meta.source`: the patent and example, the book and page, or the measurement it was fitted to.
- Do not submit prescriptions copied from a source whose terms do not allow redistribution.

## Sign off

Lensed uses the Developer Certificate of Origin 1.1 (https://developercertificate.org).
Each commit carries a line that certifies you wrote the change or have the right to submit it under the project's license:

```
Signed-off-by: Your Name <your.email@example.com>
```

`git commit -s` adds the line.
Contributions are licensed under the Apache License, Version 2.0, the license of the project (section 5 of `LICENSE`).
