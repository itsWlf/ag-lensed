# Desktop shell

Runs the browser app in a Tauri 2 window on Windows, Linux, and macOS and draws the viewport and the Render dialog with the native engine.

`app/` serves the page and the API from a loopback server inside the shell and opens a native window on its URL. The shell serves the repository's own files: `host/web/`, `core/`, and `kernels/` in place in development, and copied as resources when packaged. The native engine is `engine/lensed-gpu`, inside the shell process. The `serve.py` sidecar starts with the first request that needs a Python library (Sidecar).

## Launch

`app/src-tauri/src/lib.rs` runs these steps:

1. Sets the web view's environment before any web view exists (Platforms).
2. Finds the repository root: the repository two levels above `app/src-tauri` in a debug build, or the `repo` folder of the packaged resources in a release build. The other one is the fallback.
3. Starts its server (`app/src-tauri/src/server.rs`) on a free loopback port, serving that root and the API (Routes).
4. Opens the main window at `http://127.0.0.1:<port>/`. On Linux the window opens on `about:blank`, turns on the WebKit feature `WebGPU` when WebKitGTK has it, and then loads the URL.
5. Builds the native menu (File, View, Help) and registers it on the window.
6. Registers the `lensed_api` command and the native render and viewport commands (`app/src-tauri/src/native/`) with the repository root.
7. Kills the sidecar process, when one runs, on exit: the Quit menu item, the window's close button, or an external close request.

| Setting | Value |
|---|---|
| Window size | 1800 by 1100 |
| Window title | Lensed |
| Server bind address | `127.0.0.1` |

- When the server cannot bind a port, the shell shows a native error dialog and exits.
- `--link <path>` on the command line names a host link file (`docs/SCENE.md`, Host links), which the page opens.
- The engine is created on the first render or when the viewport starts.
- Relative paths resolve against the repository root, which holds `kernels/`.

## Platforms

The platform parts of `app/src-tauri/src/lib.rs` are behind `cfg` gates.

| | Windows | Linux | macOS |
|---|---|---|---|
| Web view | WebView2 | WebKitGTK 4.1 | WKWebView |
| Web view environment | `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` is `--enable-unsafe-webgpu --enable-features=WebGPU`, plus `--remote-debugging-port=<port>` | `WEBKIT_INSPECTOR_HTTP_SERVER` is `127.0.0.1:<port>` when remote debugging is on | none |
| Environment interpreter | `host/py/.venv/Scripts/python.exe` | `host/py/.venv/bin/python` | `host/py/.venv/bin/python` |
| Fallback command | `py` | `python3` | `python3` |
| Sidecar ends with the process | job object | `PR_SET_PDEATHSIG` | `serve.py --end-with` |
| Open log folder | `explorer` | `xdg-open` | `open` |
| Bundle targets | `nsis` (`tauri.conf.json`) | `deb`, `appimage` (`tauri.linux.conf.json`) | `app`, `dmg` (`tauri.macos.conf.json`) |

- The Tauri CLI and `tauri-build` merge `tauri.<platform>.conf.json` over `tauri.conf.json`.
- On macOS the menu bar also holds the application menu (About Lensed, Hide, Hide others, Show all, Quit) and an Edit menu (Undo, Redo, Cut, Copy, Paste, Select all), which carries the clipboard keys of the page.

### Linux

WebKitGTK 2.52.6 (Ubuntu 26.04) lists a feature named `WebGPU`, and the shell turns it on, but `navigator.gpu` stays undefined in the page. Without WebGPU:

| Part | Linux |
|---|---|
| Page, lens view, rig panel, sources, sidecar | works |
| Viewport | the native engine draws it |
| Peak readout | the native engine reads it back |
| Render dialog, frames and STMaps | the native engine writes them |
| Viewport with a frame sequence open | not drawn: the playback cache is the browser engine's |
| Browser engine (the `native` button off) | not drawn: the viewport shows no frame |
| Library previews not stored by the sidecar, the live lens preview | not drawn: `host/web/panes/lensPreview.js` needs WebGPU |
| Export sequence (`host/web/export/sequence.js`) | fails: it needs WebGPU |

Measured on 2026-11-13 under WSL2 and Xvfb, where the native engine's adapter is llvmpipe (Vulkan, a CPU rasterizer), on the Double Gauss test emitter scene of `native_equivalence.rs` with the sensor noise off:

| Measured | Value |
|---|---|
| Native viewport frame, 724 by 483 | 3.9 to 4.4 s (pack 0.95 s, draw and read back 2.9 to 3.3 s) |
| Readback at 1920 by 1280 | sum 17387.93, peak 10.2253 |
| Render dialog, every layer, every ghost, PNG, both STMaps | 13.1 s; one EXR of 201 channels, `lensed:engine` `lensed-gpu` |
| Frame server | answers with `VGF1` frames and refuses a wrong token |
| `lensed_view_plate`, `lensed_set_plate` with a raw body | accepted |

## Web version

`host/web/webNote.js` shows the Web version label in the top bar when the page runs outside the shell; its panel lists what the desktop app adds, from what the page found at start.

| Line | Desktop app | Browser, `serve.py` with the sidecar | Browser, no `serve.py` |
|---|---|---|---|
| The native engine for the viewport and for renders | yes | listed | listed |
| Depth of field | yes | listed | listed |
| Saving scenes and lens presets to a chosen file (the web version downloads them) | yes | listed | listed |
| EXR, TIFF, DPX, WebP, BMP, TGA, and GIF plates and sequences | yes | yes | listed |
| Video files | yes | yes | listed |
| Lights and cameras read from USD stages | yes | yes | listed |
| Rendering EXR frames and STMaps to disk | yes | yes | listed |
| Open in Lensed from the Nuke panel | yes | yes | listed |
| Lens packs | yes | yes | listed |

- `serve.py` without the sidecar lists the sidecar lines too.

## Log

The log folder holds the shell's log, the sidecar's log, and the files that record how the last run ended (`app/src-tauri/src/report.rs`).

| Platform | Log folder |
|---|---|
| Windows | `%LOCALAPPDATA%\com.lensed.app\logs` |
| Linux | `~/.local/share/com.lensed.app/logs` |
| macOS | `~/Library/Logs/com.lensed.app` |

| File | Holds |
|---|---|
| `lensed.log` | The shell's log through `tauri_plugin_log`: warnings and errors of every module, and the shell's own information messages, with UTC times. A debug build also logs information messages of every module and copies the log to standard output. |
| `lensed_<date>.log` | The rotated log: `lensed.log` moves here when it reaches 1 MB; one rotated file is kept. |
| `sidecar.log` | The sidecar's stdout and stderr, overwritten on every start of the sidecar. |
| `running-<process id>.txt` | The marker of a run in progress, written at start and removed on a clean exit. |
| `crash.txt` | The crash note of the last panic: time, version, panic message, location, thread, and the native engine's adapter and backend. |
| `crash-previous.txt` | The crash note of the run before, moved there at start. |

- A marker whose process no longer runs is a run that did not exit cleanly: a panic, a kill, or a GPU driver crash. The marker of a process that still runs, another window of the app, is left alone.
- A panic the native engine recovers from also writes a crash note; the run still exits cleanly.
- The crash note and the diagnostics reduce every path to its file name.

## Native menu

| Menu | Items |
|---|---|
| File | New, Open... (Ctrl+O), Save (Ctrl+S), Save As... (Ctrl+Shift+S), Open Lens..., Save Lens, Save Lens As..., Install Lens Pack..., Render, Quit (Ctrl+Q) |
| View | Reload, Developer tools, Fit, Actual size, Native viewport (a check item) |
| Help | Report a problem, Copy diagnostics, Open log folder, About |

| Items | Handled by |
|---|---|
| Reload, Developer tools, Open log folder, About, Quit | the shell, in Rust; Quit asks the page first while it has unsaved changes (Scene files) |
| New, Open, Save, Save As, Open Lens, Save Lens, Save Lens As, Render | a `native:action` Tauri event with the item's id (`new-scene`, `open`, `save`, `save-as`, `open-lens`, `save-lens`, `save-lens-as`, `render`), which `app.js` runs as the top bar's buttons |
| Install Lens Pack | a `native:action` event (`install-pack`), which `app.js` runs as the library's Install button (`docs/PACKS.md`, Desktop app and `serve.py`) |
| Fit, Actual size, Native viewport | a `native:action` event (`fit`, `actual-size`, `native-viewport`), which the viewport listens for |
| Report a problem, Copy diagnostics | a `native:action` event (`report-problem`, `copy-diagnostics`), which `host/web/report.js` listens for (Problem reports) |

About shows the version, the git commit the shell was built from, the server's port, and the sidecar's state. Open log folder opens the log folder in the platform's file manager.

The page handles Ctrl+O, Ctrl+S, and Ctrl+Shift+S as well; a command asked for twice within 400 ms, by the menu and the page, runs once (`fileCommand` in `host/web/app.js`).

## Problem reports

`host/web/report.js` serves the Help menu's Report a problem and Copy diagnostics. The shell gives its part of the diagnostics (`lensed_diagnostics` in `app/src-tauri/src/report.rs`), the page adds its own, and `host/web/io/diagnostics.js` formats the text.

| Command (`app/src-tauri/src/report.rs`) | Does |
|---|---|
| `lensed_diagnostics` | Returns the shell's lines, the end of `lensed.log`, the last run, and the user names the page removes. |
| `lensed_last_run` | Returns whether the last run exited cleanly and its crash note. |
| `lensed_open_issue` | Opens a new issue URL of the repository in the default browser with the platform's opener (`explorer`, `xdg-open`, `open`); refuses any other URL. |
| `lensed_copy_text` | Puts text on the clipboard: the Windows clipboard, `pbcopy` on macOS, `wl-copy`, `xclip`, or `xsel` on Linux, else the page's clipboard. |

| Item | Does |
|---|---|
| Copy diagnostics | Copies the diagnostics text to the clipboard; the status bar confirms. |
| Report a problem | Copies the diagnostics text and opens `https://github.com/sethgjosephson/lensed/issues/new?template=bug_report.yml` in the default browser, with the version, operating system, GPU, and diagnostics filled in. |

| Line | Value | From |
|---|---|---|
| Lensed | Version, build (debug or release), and git commit | shell |
| OS | Operating system name, version, and architecture | shell |
| GPU, Driver, Backend | The native engine's adapter, its driver, and its backend (Vulkan, Dx12, Metal); "Native engine: not started" before the engine starts | shell |
| Viewport | `native` or `WebGPU` | page |
| WebGPU adapter | Vendor, architecture, and description of the page's WebGPU adapter, while the viewport draws with WebGPU | page |
| Last native message | The last status bar error about the native engine | page |
| Last error | The last status bar error, when it differs | page |
| Window | Window size in CSS pixels and the device pixel ratio | page |
| Plate | The plate's extension and size, or `none` | page |
| Lens | The rig's name | page |
| Sections on | The count and the row keys of the rig's effect switches that are on (`ROW_SWITCHES` in `core/switches.js`) | page |
| Python helper | `idle`, `running`, or `failed`, with the start error when it failed | shell |
| Python last error | The last line of `sidecar.log` that names an error, traceback, or exception | shell |
| Last run, Crash note | "closed unexpectedly" when the last run did not exit cleanly, and its crash note | shell |
| Log | The last 20 lines of `lensed.log` | shell |

- Every path is reduced to its file name, a home folder to `~`, and the account name and the home folder's name are replaced with `<user>`.
- The text holds no rig contents and no plate name.
- The link fills the form's fields by their ids (`where`, `version`, `os`, `gpu`, `diagnostics`). A link longer than 2000 characters drops lines from the end of the diagnostics and ends them with a line that says so; the clipboard holds the full text.
- When the last run did not exit cleanly, the page shows "Lensed closed unexpectedly last time." above the status bar, with Report (Report a problem, its crash note in the diagnostics) and Dismiss. The notice blocks nothing, and nothing is sent without the user submitting the form.
- The issue form is `.github/ISSUE_TEMPLATE/bug_report.yml`; blank issues stay enabled (`.github/ISSUE_TEMPLATE/config.yml`).

## Page bridge

`host/web/io/native.js` connects the page to the shell.

| Export | Does |
|---|---|
| `isNative()` | Reports whether the shell is present. |
| `onAction(name, fn)` | Subscribes to one `native:action` id. |
| `onSidecarStatus(fn)` | Subscribes to the `sidecar:status` event, `{state, message}`, sent while the shell starts Python. |
| `browse(kind)` | Opens a native file dialog through the Tauri dialog plugin, in the folder of the last choice. |
| `saveDialog(kind, suggested)`, `openDialog(kind)`, `writeFile(path, text)` | Ask for a scene or lens preset path, open and read one, and write one (Scene files); `openDialog('pack')` opens and reads a lens pack zip. |
| `showPacksFolder()` | Opens `packs/` of the user lens folder in the file manager (`lensed_show_packs_folder`). |
| `confirmAction(title, message, ok)` | Asks a question with the buttons `ok` and Cancel (`lensed_confirm`), or with the browser's confirm dialog outside the shell; resolves to true for `ok`. |
| `setDocumentState(title, dirty)`, `askUnsaved(name)`, `onCloseRequested(fn)`, `closeWindow()` | Set the window title and the unsaved changes flag, ask about unsaved changes, subscribe to a close request the shell held back, and close the window without asking. |
| `renderNative(options, onProgress, signal)` | Runs the Render dialog's job on the native engine. |
| `createNativeViewport()` | Returns the page side of the native viewport. |

`kind` is `exr`, `usd`, `video`, `source`, or `folder`, as for `/api/browse` of serve.py.

`host/web/io/transport.js` carries the page's API requests. `transport.request(url, init)` takes what `fetch` takes and resolves to a `Response`.

| Where the page runs | Request | Goes through |
|---|---|---|
| A browser | every request | `fetch` to serve.py |
| The shell | a JSON body, or none, and a JSON answer | the `lensed_api` command |
| The shell | a binary body or a binary answer: `/api/upload`, `/api/exr/write`, `/api/exr/preview`, `/api/video/frame`, `/api/link/view`, `GET /api/lenses/thumb`, `GET /api/lenses/file`, `POST /api/packs/install` | `fetch` to the shell's server |
| The shell | a file of the page or of `lenses/` | `fetch` to the shell's server |

- `lensed_api` takes `{method, target, body}` and returns `{status, body, python}`; the transport turns it into a `Response` with that status.
- `python` is the number of times the sidecar has started when the answer came from it; the server sends the same number in the `X-Lensed-Python` header. `sidecar.js` reads `/api/health` again when it changes.
- `sidecar.browse(kind)` opens the shell's dialog in the shell and asks `/api/browse` of serve.py in a browser.
- `app.js` shows each `sidecar:status` message in the status line.

## Scene files

`app/src-tauri/src/files.rs` saves and opens scene files and lens presets for the page (`docs/SCENE.md`, Scene files and Lens presets).

| Command | Arguments | Does |
|---|---|---|
| `lensed_file_save_dialog` | `kind`, `suggested` | Opens the Save dialog (title, file types, and file name of `kind`, `scene` or `preset`) and returns the chosen path, or null. |
| `lensed_file_open_dialog` | `kind` | Opens the Open dialog and returns `{path, name, text}`, `{path, name, bytes}` for a `.zmx` or `.zip` file, or null. |
| `lensed_file_write` | `path`, `text` | Writes a path chosen in one of these dialogs this session, through a temporary file in the same folder, flushed to disk and renamed over the target. |
| `lensed_document_state` | `title`, `dirty` | Sets the window title and the unsaved changes flag. |
| `lensed_ask_unsaved` | `name` | Asks "Save the changes to <name>?" with Save, Don't Save, and Cancel, and returns `save`, `discard`, or `cancel`. |
| `lensed_close_window` | none | Clears the flag and closes the main window. |
| `lensed_confirm` | `title`, `message`, `ok` | Asks `message` in a warning dialog over the main window with the buttons `ok` and Cancel, and returns true for `ok`. |
| `lensed_show_packs_folder` | none | Makes `packs/` of the user lens folder when it is missing, opens it in the platform's file manager, and returns its path. |

| Dialog | File types offered |
|---|---|
| Open | scenes and rigs (`.json`), prescriptions (`.txt`, `.dat`, `.lens`, `.zmx`) |
| Open Lens | lens presets and rigs (`.json`), prescriptions |
| Save | Lensed scene (`.json`), offered as `<rig name>.lensedscene.json` |
| Save Lens | lens preset (`.json`), offered as `<lens name>.lens.json` |
| Install Lens Pack (`kind` `pack`) | lens pack (`.zip`) |

- `lensed_file_write` refuses a path the user did not choose in a dialog. A lens pack zip chosen in the Open dialog is not added to the paths it writes.
- While the flag is set, closing the main window (`WindowEvent::CloseRequested`) and quitting (`RunEvent::ExitRequested`) are held back and the shell sends `native:close-requested`; the page asks and closes the window with `lensed_close_window` or leaves it open.
- A close request after one the page left unanswered for 10 s (`ANSWER_WAIT`) closes the window.
- A host link window does not set the flag; Accept and Cancel close it with `lensed_close_window`.

`app/src-tauri/tests/scene_file_roundtrip.rs` writes a scene with an EXR plate, the same file as a depth layer, depth of field at quality `low`, and a lookalike lens as `lensed_file_write` writes it, moves its folder, reads it as `lensed_file_open_dialog` reads it, finds the footage by the file table's relative paths, and requires the native viewport frames before and after to agree within one code value on 99.9 percent of the bytes.
It also checks that a read only scene file and a path into a missing folder are not written and leave no temporary file.
The Save and Open dialogs are not driven by a test.

## Native render

Inside the shell, `runRender` in `host/web/export/jobs.js` hands the Render dialog's job to `renderNative`.

- `options.engine` (`native` or `browser`) picks the path. Without it the native path is taken when `isNative()` is true.
- The page steps the app through the frames (`gotoFrame`), and emitters come from the extraction and tracking of the viewport, USD and position sources included.
- For each frame the page sends a scene document (`core/scene.js`): the rig document inline with the Mix gains folded in (`mixDoc`, `docs/RENDERING.md`), the loaded EXR plate or sequence by path in `inputs`, the frame number, and the frame's emitter list in `emitters.list` (`docs/ENGINE.md`, Scene).
- Without `emitters.list` the shell takes the scene's emitters as `lensed render` does (`docs/SCENE.md`, Emitters on the command line).
- The shell packs the frame with `lensed-pack`, reads the plate with `lensed_pack::plate`, draws it on one `lensed-gpu` engine, and writes the files in Rust (`app/src-tauri/src/native/`).

Commands (`app/src-tauri/src/native/mod.rs`):

| Command | Arguments | Does |
|---|---|---|
| `lensed_render_begin` | none | Clears an earlier cancel and returns `{engine}`: the adapter, backend, and layer format, or "" before the first render. |
| `lensed_render_frame` | `scene`, `options` | Writes one frame. |
| `lensed_render_stmaps` | `scene`, `options` | Writes the STMaps of the scene's rig. |
| `lensed_render_cancel` | none | Stops the running command at its next step. |
| `lensed_set_plate` | raw body | Keeps a plate the page decoded itself (PNG, JPEG, HDR). |

| `lensed_render_frame` option | Value |
|---|---|
| `outputDir`, `pattern`, `fileType`, `png`, `layers`, `ghostScale` | the dialog's settings |
| `frameIndex`, `frameCount` | the index of the frame in the run and the number of frames |
| `sequenceName` | the name of the loaded sequence |
| `runElapsedMs`, `meanFrameMs` | the time since the run started and the mean time of the frames written |
| `pagePlate` | the key of a plate sent with `lensed_set_plate` |
| `platePath` | a linear Rec. 709 EXR copy of the plate written through `/api/exr/write` |
| `stats` | also returns the sum and peak of every layer |

- `lensed_render_frame` reads the scene's `inputs.depth` at the frame's number, and without a plate the layers composited front over back are the plate.
- `lensed_render_frame` resolves to `{path, png, frame, width, height, layers, emptyGhosts, emitters, bytes, ms, packMs, renderMs, writeMs, engine, plate}`.
- `lensed_render_stmaps` takes `{outputDir, mono, chromatic}` and resolves to `[{path, width, height, invalid}]`.
- `lensed_set_plate` takes float32 RGB in the working space, with headers `lensed-key`, `lensed-width`, and `lensed-height`.
- A rejected command rejects with `{code, message, copyPath}`; `code` is `error`, `canceled`, or `plateRefused`.
- Progress arrives as `render:progress` events with the fields `onProgress` receives (`stage`, `frame`, `frameCount`, `layer`, `layerCount`, `elapsedMs`, `etaMs`, `message`).
- Every native message starts with `native:`, which the dialog shows as its stage text.
- There is one engine per app, created on the first render and reused across frames and runs.
- A panic inside the engine drops it, and the next render creates a new one.
- Commands run on a blocking thread.

Files, as the browser path writes them:

| File | Holds |
|---|---|
| One multi layer EXR per frame | beauty as bare R, G, B, then the requested layers in layered EXR order; float16 or float32; zip with one scanline per block; the `lensed:` header attributes plus `lensed:engine` |
| PNG, optional | the beauty frame, 8 bit sRGB, at `render.exposure`; with the sensor response on, the response of a second read with every layer at `2^render.exposure` (`docs/schema/sensor.md`) |
| STMaps | mono and chromatic (`kernels/stmap.wgsl` on the engine's device, zip) |

- Ghost resolution layers are upsampled bilinearly to the sensor size.
- Relative output paths resolve against the output root (User folders), as serve.py resolves them.

Refused plates:

- The native plate reader refuses a format other than EXR, PNG, or JPEG, channels it cannot find, and a color space that needs OpenColorIO.
- `lensed_render_frame` then rejects with `plateRefused` and the path `<project>/plates/<name>.linear.exr`.
- The page rebuilds the plate from the previews of `/api/exr/preview` (`plateImage` in `host/web/gpu/plate.js`), has `/api/exr/write` write it there as a linear Rec. 709 EXR, says so in the progress, and renders the frame again from that copy.

Permissions:

- The app's commands are declared in `build.rs` (`tauri_build::AppManifest`), which generates their `allow-` permissions under `app/src-tauri/permissions/autogenerated/` (gitignored, rebuilt by every build).
- Tauri treats the server's loopback URL as a remote origin. `capabilities/default.json` lists `http://127.0.0.1:*` under `remote` and grants those permissions.

`app/src-tauri/tests/native_equivalence.rs`:

- Renders the Double Gauss test emitter scene (every artifact section on, one emitter at (6, 4) degrees, frame 3) through `Renderer::render_frame`, the code `lensed_render_frame` runs.
- Compares the layer sums of that EXR with `tests/equiv/app.browser.json`, the layer sums and peaks of the EXR that `runRender` writes on the browser path for the same scene (`node tools/refs.mjs`).
- Compares the layer sums at their own resolution with `tests/equiv/emitter.js.json`, which `node tools/refs.mjs` writes.
- Requires sums within 1e-4 relative, the noise layer excepted.

## Native viewport

Inside the shell, `host/web/panes/viewport.js` draws its frames with the native engine.

- When the page starts, `lensed_view_begin` creates the engine (the one the Render dialog uses) and the viewport switches to it.
- The Render dialog's frames and the viewport each hold their scene in a `Session` of `engine/lensed-session`, and the two sessions share the engine.
- When the engine cannot start, the browser engine keeps drawing and the status bar says why, and that depth of field is not drawn while the rig has it on.
- The `native` button in the viewport header and View > Native viewport switch between the two engines at runtime.
- The check item is set through `lensed_view_mode`, and the GPU indicator in the top bar reads `native` or `WebGPU`.
- A frame that fails on the native engine is drawn again with the whole scene sent anew. When the second frame in a row fails, the viewport switches to the browser engine with a message, which says that depth of field is not drawn while the rig has it on (`host/web/panes/nativeFailure.js`).
- An error of the depth of field stage keeps the native engine on and the last frame shown, with "Depth of field was not drawn: <error>" in the status bar. The next change draws again, and the error is cleared when a frame is drawn.
- While a frame sequence is open, the browser engine's playback cache draws the frames (Sequence playback in `docs/RENDERING.md`). The native engine has no playback cache.

### Idle trim

A thread of the shell releases the engine's GPU memory while no renderer call runs (`start_idle_trim` in `app/src-tauri/src/native/mod.rs`).

| Setting | Default | Does |
|---|---|---|
| `LENSED_IDLE_TRIM_MS` | 3000 | Sets the idle time after which the engine releases what a frame makes again by itself (`Trim::Scratch`); 0 turns it off. |
| `LENSED_IDLE_RELEASE_MS` | 30000 | Sets the idle time after which it releases the scene's layers and tables as well (`Trim::Scene`); 0 turns it off. |

- The thread looks every 500 ms and takes the renderer only when it is free.
- After `Trim::Scratch` a view change still draws from the layers; after `Trim::Scene` the next frame sets the scene again from the packed scene the engine keeps in system memory.
- The depth of field frame stays in system memory through both, so the next frame does not render it again.

### Two engines

- While the native engine draws the viewport, the browser engine holds no plate: the page keeps the decoded plate and gives it to the browser engine when it draws again (`syncBrowserPlate` in `host/web/panes/viewport.js`).
- The browser engine still holds the layers of the last rig it drew; a sequence draws through it in either mode.

### Frame request

| Part | Holds | Sent |
|---|---|---|
| Scene | the rig the viewport draws (the layer panel's `applyToRig` of the page's rig), the emitter list, and the frame number | each when it differs from what was last sent |
| Plate | float32 RGB in the working space | through `lensed_view_plate` |
| Depth layers | the scene's `inputs.depth` (`docs/SCENE.md`), read by the shell at the viewport's frame | through `lensed_view_depth` |
| View | `render.exposure`, the layer panel's view gains (`renderGains`), the isolated ghost, the display size, `draft`, and `display` | with every frame |

- A frame after a scene change packs the scene with `lensed_pack::pack_incremental`. A frame with no scene change draws the packed scene again.
- An exposure change alone is a view change.
- Ghost culling (`ghosts.minEnergy`) reads `render.exposure` when the scene is packed. Once the exposure has rested for 250 ms, the page sends the rig again and the scene is packed at the new exposure.
- Two frames may be in flight: the page requests the next frame once the frame before the last one has been painted, or 250 ms after it requested the last one.
- The peak readout reads the frame back 400 ms after a frame is painted, and not while a frame is in flight.
- A depth layers read that fails leaves the viewport without depth layers, as with none set. Its error starts with `viewport depth layers:` (`DEPTH_ERROR` in `app/src-tauri/src/native/viewport.rs`) and fails one frame: the page shows it as "Depth layers: <error>" in the status bar and as the "no depth" notes, draws the next frame natively, and asks for the layers again after a frame change. It does not count toward the frames that switch the viewport to the browser engine.

### Incremental packing

`pack_incremental(cache, scene)` (`engine/lensed-pack/src/incremental.rs`) returns the bytes `pack_scene` returns for the same scene and rebuilds only the parts whose inputs changed.

| Part | Kept until this changes |
|---|---|
| Field table (lens field probes and their fits) | the normalized lens, `ghosts.maxReflections`, the entrance pupil, start plane, sensor z, and sensor size |
| Starburst texture, mip levels, and profiles | the rig other than its view fields (exposure, primary, ghosts, ghost scale, primary source, flare output, plate effects output, output filter), name, camera, sources, ghosts, glare, lens blur, sensor stages, and starburst enabled, gain, and size; and the wavelengths |
| Lens blur atlas | the rig other than its view fields (with `render.plateEffectsOutput` kept), name, camera, sources, ghosts, starburst, glare, contamination, sensor stages, and lens blur enabled and mix |
| Glare kernel | the rig other than its view fields, name, camera, sources, ghosts, starburst, lens blur, contamination, sensor stages, and glare enabled, gain, and veil; and the sensor resolution |
| Contamination model, screen, scattered fractions, and halo kernel | the rig other than its view fields, name, camera, sources, ghosts, glare, lens blur, sensor stages, and starburst gain; the wavelengths; and the sensor resolution |
| Contamination section (the patterns of every emitter) | the model, the rig other than its flare tint, its lens blur and depth of field sections, and its sensor dust, sensor stage, and response sections (the bloom and halation switches kept), the emitters, and the plate |
| Halation splats | the rig other than its name, camera, ghosts, starburst, glare, lens blur, depth of field, contamination, exposure, flare tint, and its bloom, sensor dust, and response sections; the emitters, the layer size, whether a plate is loaded, and the share of light the contamination screen passes |
| Edge scatter splats | the lens, the iris, the sensor size, resolution, and plane, the wavelengths, the color space, the edgeScatter section other than its gain, the emitters, and the pattern layer size; the gain scales the splats when they are packed |
| Depth of field section (the shot, the frame's lens tables, and the contamination screens) | the rig other than its view fields, name, camera, sources, ghosts, starburst, glare, lens blur, and sensor stages; the texture images; the frame size, the plate size, and `depthOfField.plateOverscan` |
| Plate texture | the plate's values |
| An emitter's table slots and its mesh words per path | the emitter at its index, the field table, the plate, the iris, the sensor size and resolution, the wavelengths, the exposure, `ghosts.gridSize`, `minEnergy`, `cullPeakFraction`, `culledGridSize`, and `cellPixels`, `render.ghostScale`, `render.flareOutput`, `sources.threshold`, the ghosts' gains and tints, and whether the plate is the primary image |

- The view fields every key leaves out include the flare tint, which only the response reads.
- The starburst, lens blur, glare, contamination, edge scatter, depth of field, and halation parts keep the last two builds.
- `render.primary`, `render.ghosts`, `sensor.bloom.enabled`, and the ghosts' enabled flags only choose which paths are drawn.
- The ghost scale and the flare output set the footprint word of ghost meshes and the grid of `ghosts.cellPixels`.
- An emitter drag rebuilds the meshes of the emitter that moved. When the emitter enters a field angle whose probes were not traced, those probes are traced.
- `engine/lensed-pack/tests/incremental.rs` packs sequences of rig, iris, emitter, ghost, lens, and plate edits both ways and requires identical bytes.

### Display

A frame is `Engine::display(view, size)` (`engine/lensed-gpu/src/display.rs`).

- The layers are drawn and composited at the view's exposure and gains through `fsDisplay` of `kernels/composite.wgsl`, the entry point the browser engine draws its canvas with, into an rgba8unorm texture at the display size.
- Only that texture is read back: width by height by 4 bytes, 3.8 MB at 1200 by 800.
- When the sensor response replaces the composite, its image is drawn with `fsDisplay` of `kernels/response.wgsl`.
- Both entry points add triangular dither of one 8 bit code value peak, fixed per display pixel, before the target rounds to 8 bits (`dither8`).
- The view's `display` picks the view transform: `clip` clips each channel to [0, 1], and `rolloff` (the viewport's default) applies `rolloff` of the same kernels.
- The image is fit inside the display with its aspect ratio kept.
- The display size is the viewport's displayed size in device pixels, at most the sensor size. Zooming to a different size draws again, and panning does not.
- The page draws the frame on a 2D canvas with `putImageData`, laid out and transformed as the WebGPU canvas is.

Draft quality follows the Draft panel (`host/web/gpu/draft.js`, mode `interactive` by default), as in the browser engine.

- The page sends the authored rig and the panel's settings (`draft`, null for full quality) as a scene change, and the shell's session drafts the rig with `lensed_pack::draft::drafted`, as the browser engine's packer does: the grid, culled grid, wavelength, resolution, pattern scale, and ghost scale caps, or the `real` preset's `minEnergy` 0 and wavelengths, with the starburst at the authored rig's wavelengths.
- The first frame after the interaction sends `draft` null.
- `draft` in the view only labels the frame.

Peak readout:

- The readout reads the composite at exposure 0 through `lensed_view_readback`, which returns the sum and the peak computed in the shell, as `measurePeak` computes them from the browser engine's readback.
- This is the only float readback of the full sensor the viewport makes.
- The page asks for it 400 ms after the last frame.
- A request for the scene, view, and exposure of the last one returns the last result without drawing.

### Frame server

Frames reach the page from a loopback HTTP server in the shell (`app/src-tauri/src/native/frame_server.rs`).

| Request | Does |
|---|---|
| `POST http://127.0.0.1:<port>/frame/<token>` with the text body `{view, scene, session, seq}` | Applies the scene change, when there is one, and draws one frame. |
| `GET .../frame/<token>?view=<JSON>` | Draws a frame without a scene change. |
| `GET http://127.0.0.1:<port>/progress/<token>` | Answers the progress report of the frame being drawn as JSON (Frame progress), without waiting for the frame. |

| Frame bytes | Content |
|---|---|
| Header, 32 bytes, little endian | `VGF1`, width, height, a flag word, and the pack, draw and read back, upload (`Engine::set_scene`), and total times in milliseconds as float32 |
| Flag word | bit 0 set when the scene was packed for the frame, bit 1 set for a draft frame |
| Pixels | RGBA8 |

- `session` names the page load and `seq` numbers its frames. The server draws the frames of a session in the order of their numbers, and a frame waits at most one second for the one before it.
- A `POST` with a scene change, or with a view other than that of the session's last `POST`, records the change on the viewport's progress handle as it arrives (`docs/ENGINE.md`, Cancel), so the frame being drawn, which does not show it, stops at its next unit of GPU work once the change has waited 200 ms. The stopped frame answers `409 Conflict` with the body `canceled`, and the page drops it without painting.
- A frame whose turn comes after a later frame of its session has arrived applies its scene change and answers `409 Conflict` without drawing.
- The server binds `127.0.0.1` on a free port, answers only paths carrying a random token of 128 bits made at startup, and allows any origin.
- `lensed_view_begin` returns the server's URLs.
- When the server cannot start, the page sends the scene change with `lensed_view_scene` and asks for frames with `lensed_view_frame`, which returns the same bytes as the command's raw response.

Transports, as the median time from request to decoded pixels less the time the shell spent drawing, for a 1200 by 800 frame of the Double Gauss with one emitter on the GeForce RTX 4080 SUPER:

| Transport | Time |
|---|---|
| Loopback server | 8 ms |
| A command's raw response | 27 to 38 ms |
| The `lensed` custom protocol (`register_asynchronous_uri_scheme_protocol`) | 26 to 36 ms |
| A Tauri channel with a raw payload | 28 to 39 ms |

### Frame progress

The viewport header's frame text and a bar along the top edge of the image show the frame in progress (`host/web/ui/frameProgress.js`, `docs/MODULES.md`, Frame progress).

- A native frame begins on the viewport's progress handle (`Viewport::progress`, the session's handle, `docs/ENGINE.md`, Progress) once it holds the renderer, numbered with its frame number `seq`, and ends when it is drawn or fails.
- The page reads `progressUrl` every 100 ms while a native frame is in flight and gives each report to the frame whose `seq` it names.
- Without the frame server the page has no report, and the bar of a native frame is indeterminate.
- A readback of the peak readout draws on the same handle and leaves it idle.
- The depth of field stage's `bands` and `exact` steps count parts the GPU has finished, so the bar of a full mode frame rises as the frame runs.

### Cancel

- `lensed_view_scene`, `lensed_view_plate`, and `lensed_view_depth` record their change on the viewport's progress handle before they wait for the renderer (`view_change`), so a frame in flight stops and the command returns without waiting for it.
- A frame stopped this way fails with the code `canceled`, which the page drops without painting.
- Without the frame server, the page sends a frame's scene change with `lensed_view_scene` as soon as the frame is asked for, and does not draw a frame that a later frame request overtook while it waited.
- `lensed_render_cancel` also stops the Render dialog's frame between the depth of field stage's units of GPU work.
- When the app quits, it cancels the frame in flight and waits up to 5 seconds for the renderer before the process ends.

| Case, 960 by 540 depth layer with every pixel in the exact splat, Double Gauss at f/4, 2026-12-02 | Time |
|---|---|
| Scene change during a full mode frame to the draft frame it asks for (`viewport_cancel.rs`) | 0.21 s |
| `view_change` during a full mode frame, to its return | 0.21 s |
| A new view during a full mode frame, with a request overtaken while it waits, to the newest frame (`viewport_cancel.rs`) | 0.36 s |

### Interaction rates

Measured in the debug build over the WebView2 debug port at a display size of 1200 by 800, on the Double Gauss as `lenses/` defines it with one test emitter (8, 4 degrees, radiance 20000, radius 0.1 degrees), with input every 16 ms for 3 seconds. Frames per second count painted frames.

| Interaction | Input | Native | Browser engine |
|---|---|---|---|
| Exposure scrub | `render.exposure` through `app.edit` | 61.4 fps | 61.1 fps |
| Emitter drag | the test emitter's position | 60.8 fps | 61.5 fps |
| Layer toggle | key 3, the ghosts row, 600 ms apart; median over 20 toggles of the time from the key to the painted frame | 18 to 23 ms | 11 to 24 ms |

With 512 emitters (a grid of 32 columns half a degree apart):

| Interaction | Native | Browser engine |
|---|---|---|
| Exposure scrub | 2.3 fps | 5.6 fps |
| Emitter drag | 1.7 fps | 6.3 fps |
| Layer toggle, ghosts off | 90 ms | 630 to 1220 ms (off and on) |
| Layer toggle, ghosts on | 740 to 1090 ms | |

- The browser's draft also lowers the ghost grid, the wavelengths, and the resolution.
- After the GPU has been idle for a moment, the first frame takes up to several times its usual GPU time.

### Commands

`app/src-tauri/src/native/mod.rs`:

| Command | Arguments | Does |
|---|---|---|
| `lensed_view_begin` | none | Creates the engine when there is none, starts the frame server, and returns `{engine, frameUrl, progressUrl}`. |
| `lensed_view_scene` | `patch` | Applies `{rig, emitters, frame, version, session}`; fields left out keep their value. |
| `lensed_view_plate` | raw body | Sets the plate; an empty body clears it. |
| `lensed_view_depth` | `depth` | Sets the depth layers from a scene's `inputs.depth`, read again when the frame or the rig changes; null clears them. |
| `lensed_view_frame` | `view` | Draws one frame and returns its bytes. |
| `lensed_view_readback` | `view`, `exposure` | Returns `{width, height, sum, peak, exposure, ms}` of the linear composite at the sensor resolution. |
| `lensed_view_mode` | `native` | Sets the check mark of View > Native viewport. |

- `frameUrl` and `progressUrl` are null when the server could not start.
- `lensed_view_scene` applies a part only when `version` is newer than that of the part's last change in the same `session`, or when there is no `version`. It normalizes the rig (`normalize_scene` of `lensed-core`).
- `lensed_view_plate` takes float32 RGB in the working space with headers `lensed-width` and `lensed-height`.
- `view` is `{exposure, layerGains: {primary, ghost, plate: {on, gain}}, isolate, width, height, draft, display}`.
- The viewport keeps its scene apart from the Render dialog's. A Render dialog frame sets its own scene on the shared engine, and the viewport sets its scene again on its next frame from its packing cache.
- `app.fileBusy()` tells automated checks whether a file command or the open of a scene file read in the page is running.
- `app.viewportEngine` (set by the viewport) gives automated checks the engine in use (`mode`), `setMode(name)`, `nativeView`, the `view` a native frame is drawn with, `idle()`, which resolves once no frame is pending, the full quality frame that follows a draft frame included, `readback()`, the sum and peak of the linear composite at exposure 0 from the engine drawing now, and `progress`, the frame progress state with the frame text, its tooltip, and the bar as shown.

### Tests

`app/src-tauri/tests/viewport_native.rs` draws the Double Gauss at 1920 by 1280 through `Renderer::view_frame` and `view_readback` and checks that:

- View changes do not pack, and scene changes do.
- A draft frame draws its ghosts at the lower scale, and the next full frame matches the frame before it.
- A scene reached through edits draws the frame of the same scene packed from nothing, within one code value.
- The layer gains and the exposure act on the readback.
- A repeated readback returns the last result.
- The frame server answers with frames and refuses a wrong token.

It prints the times of an exposure scrub, an emitter drag, and a layer toggle with 1 and 512 emitters.

`engine/lensed-gpu/tests/display.rs` compares `Engine::display` at three sizes with `Engine::readback` sampled and encoded on the CPU, for the composite and for the sensor response image.

`app/src-tauri/tests/viewport_equivalence.mjs` (run with `node --test` after `cargo build`):

- Launches the debug build with its own WebView2 data folder.
- Loads the Double Gauss test emitter scene of `native_equivalence.rs` with the sensor noise off.
- Draws it in the viewport with each engine and compares the sum and peak of the two readbacks within 1e-4 relative.
- Compares the native display frame at the sensor size with the browser canvas at exposures 0 and 4, for that scene and for the rig as `lenses/` defines it, requiring 99.9 percent of the pixels within one code value.
- Closes the app with a close request.

| Measured | Native | Browser | Relative difference |
|---|---|---|---|
| Sum | 32330.642 | 32330.785 | 4.4e-6 |
| Peak | 22.23968 | 22.23954 | 6.5e-6 |
| Pixels within one code value | 99.99 to 100 percent | | |

- The sensor noise's random numbers are hashed on the GPU and differ between backends.
- The browser canvas is read inside the browser engine's submit, before the frame is presented.
- The GPU accumulates ghost cells in no fixed order.

## User folders

The app writes to a project folder and resolves relative output paths against an output root (`Folders` in `app/src-tauri/src/lib.rs`).

| Run | Project folder | Output root |
|---|---|---|
| Packaged app | `project` in the user files folder | the user files folder |
| Development build, `serve.py`, web version | `project/` in the repository | the repository root |

| Platform | User files folder | App local data folder |
|---|---|---|
| Windows | `%USERPROFILE%\Lensed` | `%LOCALAPPDATA%\com.lensed.app` |
| Linux | `~/.local/share/com.lensed.app` | `~/.local/share/com.lensed.app` |
| macOS | `~/Library/Application Support/com.lensed.app` | `~/Library/Application Support/com.lensed.app` |

- The project folder holds uploaded files and imported video (`plates/`), the startup scene, the linear copies of refused plates, and the gallery previews of lenses in linked folders (`lens-thumbs/`).
- The Render dialog's default output folder `out/` is under the output root.
- A packaged app reads the gallery previews it carries and writes new ones to the project folder.
- The shell passes both folders to the sidecar as `--project` and `--output-root`; a packaged app's sidecar writes its Python byte code to `pycache` in the app's local data folder (`PYTHONPYCACHEPREFIX`).
- A packaged app reads nothing from a `project` folder inside its install folder, and does not move or delete one.
- The Windows uninstaller's Delete the application data removes the app local data folder and leaves the user files folder.
- The Windows installer closes a running app, removes `repo/host/py/python` of an earlier install and the run markers in the log folder, and then copies the new files (`app/src-tauri/installer.nsh`).

## Routes

`docs/ENGINE.md` is the contract the native engine under `engine/` implements.

`app/src-tauri/src/server.rs` serves the files under the repository root with caching disabled and answers the API of serve.py (`docs/MODULES.md`, serve.py and host/py/). Every request must carry the server's own host, and an API request a same origin `Origin` header when one is present. A file under a folder or with a name that starts with a dot is not served, except the gallery previews in `lenses/.thumbs`.

The routes of `engine/lensed-session/src/api` answer these in the shell process:

| Route | Answered in Rust |
|---|---|
| `GET /api/health` | always; `sidecar` holds the sidecar's `{state, message, starts}` |
| `GET /api/lenses`, `GET` and `POST /api/lenses/thumb`, `GET /api/lenses/file` | always |
| `GET /api/packs`, `GET /api/packs/readme`, `POST /api/packs/install`, `POST /api/packs/remove` | always (`docs/PACKS.md`); an install body is read whole, at most 100 MiB |
| `GET /api/startup`, `GET /api/link/read`, `POST /api/link/write` | always |
| `POST /api/files/exist` | always |
| `POST /api/upload` | always, streamed to `<project>/plates/`; before a video replaces a stored file, a running sidecar is asked to close it (`POST /api/video/release`) |
| `GET /api/sequence` | for image files |
| `GET /api/exr/info`, `POST /api/exr/preview` | for EXR and PNG files the reader covers |
| `POST /api/exr/emitters` | for those files, in luminance mode, with a Rec. 709 working space and the lens's own focal length |
| `POST /api/exr/write` | for a framed layers body, and for raw channels without a `part/` name |
| `POST /api/depth/sample` | for the depth layers and a plate's depth channel, read with `lensed_pack::plate`; the last read is kept while its files and options hold |
| `POST /api/depth/reading` | always, read with `lensed_pack::plate`; a layer whose file does not read answers its error |

Every other request goes to the sidecar:

| Request | Library |
|---|---|
| `/api/usd/emitters`, `/api/usd/camera`, `/api/usd/inventory` | usd-core |
| `/api/video/*`, and `/api/sequence` and the `/api/exr/*` read routes on a video file | PyAV, OpenColorIO |
| `/api/link/view` | OpenColorIO |
| The `/api/exr/*` read routes on a JPEG, a Radiance HDR, TIFF, or DPX file, or another format | OpenImageIO |
| The `/api/exr/*` read routes on an EXR the `exr` crate refuses (deep data, subsampled channels), with luminance and chroma channels, or with a header attribute the reader does not name as OpenImageIO does | OpenImageIO |
| The `/api/exr/*` read routes on a PNG with a palette, a transparent color, fewer than 8 bits per sample, interlacing, pixels that are not square, or a gamma other than 1.0, 1.8, or 2.2 | OpenImageIO |
| `/api/exr/emitters` in position mode, with an ACEScg working space, with `eflMm` or `eflXMm` that differ from the lens's paraxial focal lengths, or with `imageScaleMm` that differs from the rig's image scale at `sources.assumedDistanceMm` | numpy, scipy |
| `/api/depth/sample` of a position pass, or of a DWA compressed EXR | numpy, OpenImageIO |
| `/api/exr/write` with a channel named `part/channel` | OpenImageIO |
| `/api/browse`, `/api/reveal` | none; the page does not call them in the shell |

- The page's file dialog is the shell's (`native.js` `browse`).
- For the same file the Rust routes answer what serve.py answers. `host/py/tests/test_native_routes.py` compares the two on generated files, through the `routes` example of `engine/lensed-session`.

| Compared | Agreement |
|---|---|
| `/api/exr/info` of an EXR | equal, numbers within 1e-9 relative |
| `/api/exr/info` of a PNG | equal, except that `metadata` holds only `oiio:ColorSpace`, `oiio:Gamma`, and `oiio:UnassociatedAlpha` |
| `/api/exr/preview` | within 1 code value of 255 per channel |
| `/api/exr/emitters` | counts and flags equal; `pixel`, `dir`, `distanceMm`, `angularRadius` within 1e-9 relative; `radiance` within 1e-6 relative |
| `/api/exr/write` | channel names, sample types, compression, and values equal; an upsampled layer within 1e-6 relative |
| `/api/lenses`, `/api/sequence`, `/api/startup`, `/api/link/read`, `/api/link/write` | equal as JSON |
| `/api/depth/sample` | equal as JSON, depths bit for bit |

- The sidecar's reader (OpenImageIO 3.1) does not apply a PNG's gAMA, cHRM, sRGB, or iCCP chunk or a JPEG's ICC profile or EXIF orientation to the samples; the Rust reader does not either.
- A color JPEG decoded by the Rust reader differs from the sidecar's by up to 4 code values of 255 (4:2:0, measured 2026-11-19), so JPEG files go to the sidecar.
- The emitters of the Rust route carry no `bbox`, as the sidecar's carry none.

## Sidecar

`app/src-tauri/src/python.rs` starts `serve.py` with the first request that goes to it.

1. Finds a Python interpreter under the repository root: the packaged one in `host/py/python`, else the interpreter of `host/py/.venv`, else the platform's fallback command (Platforms).
2. Sends the page `sidecar:status` with state `starting` and the reason, such as "Starting Python: USD stages are read with usd-core".
3. Picks a free loopback port and spawns `<python> serve.py <port> --project <project folder> --output-root <output root>` (User folders) with the repository root as the working directory, stdout and stderr written to the log.
4. Polls `http://127.0.0.1:<port>/api/health` and reads the sidecar's versions, channel presets, and color spaces from its answer.
5. Sends `sidecar:status` with state `running`, forwards the request, and answers with the sidecar's answer.

| Setting | Value |
|---|---|
| Health poll interval | 200 ms |
| Health timeout | 60 s |
| Sidecar bind address | `127.0.0.1` |
| Longest wait for one answer | 30 minutes |

- Later requests go to the same process. A sidecar that ended is started again by the next request.
- Every sidecar is started from one thread that lives as long as the app.
- The shell ends the sidecar when the shell process ends any way: through a job object on Windows, through `PR_SET_PDEATHSIG` on Linux, and through `serve.py --end-with <pid>` (a kqueue exit event) on macOS.
- A start that fails sends `sidecar:status` with state `failed`, and that request and the later ones answer 503 with its message, without another start.
- A copy of the app without an interpreter answers "Python is not installed with this copy of Lensed. USD stages, video files, OpenColorIO color spaces, and image formats other than EXR and PNG need it."
- When the sidecar cannot start, the Rust routes answer a JPEG and an EXR with unnamed header attributes themselves.
- `/api/health` of the shell lists the four input color spaces the Rust plate reader converts until the sidecar runs, and the sidecar's list after.

Sequence playback draws with the WebGPU renderer in `host/web/gpu/`.

Tests of `app/src-tauri/src/server.rs` and `python.rs`, none of which creates a GPU device:

| Test | Checks |
|---|---|
| `the_page_and_the_routes_answer_without_python` | static files, path cleaning, the origin check, uploads, and two requests on one connection |
| `an_exr_plate_is_read_and_written_without_python` | an EXR is listed, described, previewed, extracted from, and written with the sidecar never started |
| `python_starts_with_the_first_sidecar_route` | a USD request starts `serve.py` once, the status steps arrive in order, and a second request uses the same process |
| `a_sidecar_route_without_python_answers_503_with_one_message` | a failed start answers 503 and the Rust routes keep answering |

## npm scripts

Run from `app/`:

| Script | Does |
|---|---|
| `npm run dev` | Starts the shell against the repository in place (`tauri dev`). |
| `npm run build` | Writes the platform's bundles under `app/src-tauri/target/release/bundle/` (`tauri build`). |

Both first run `scripts/ensure-dist.js`, which recreates the `dist/` placeholder.

The bundle's resources hold a Python interpreter with the sidecar's packages, staged before `npm run build` by `tools/stage_python.py`, run with that Python 3.12:

```
python tools/stage_python.py
```

- It copies the installation of the Python that runs it to `app/src-tauri/pyenv-stage/python`, without its site packages, scripts, headers, documentation, tests, and Tk.
- On macOS that Python is the relocatable build `uv python install 3.12` installs, since the copy runs from inside the app bundle.
- It installs the packages of `host/py/uv.lock`, without the dev group, into the copy with `uv export` and `uv pip install`, run from `PATH`.
- `--pyav-wheel <wheel>` installs that PyAV wheel in place of the locked one. `tools/build_pyav_lgpl.py` builds it on Windows x64 and macOS arm64 from pinned sources: a minimal LGPL FFmpeg 9.1 with dav1d, and PyAV's source release linked against it, with the FFmpeg libraries in the wheel's `av.libs/` (`av/.dylibs/` on macOS) and their source named in `FFmpeg-SOURCE.txt`.
- It removes the console scripts the install writes and each package's `direct_url.json`, with their lines in the packages' `RECORD` files.
- It imports every sidecar package with the copy, isolated from the environment and writing no bytecode, and removes every `__pycache__` folder of the copy.
- It writes `app/src-tauri/pyenv-stage/THIRD_PARTY_NOTICES.txt` with `tools/notices.py`: the license files of the app's Rust crates, of the staged Python and its packages, and of the libraries the PyAV wheel bundles, each named with its license and the texts of `tools/licenses/` it needs.
- The FFmpeg section states the license and configuration the FFmpeg libraries report, read from the library files, and the GPL components the build carries; `tools/notices.py` warns on a GPL or nonfree component and on a license text `tools/licenses/` lacks.
- It fails when a file of the copy or the notices holds the path of the copy or of the PyAV wheel, naming the first files.

`bundle.resources` of `tauri.conf.json` copies into the bundle's `repo/` folder:

| Source | Bundle path |
|---|---|
| `index.html`, `brand/`, `core/`, `kernels/`, `host/web/`, `lenses/`, `serve.py`, `host/py/lensed_host/`, `docs/` | the same path under `repo/` |
| `pyenv-stage/python` | `repo/host/py/python` |
| `pyenv-stage/THIRD_PARTY_NOTICES.txt`, `LICENSE`, `NOTICE` | the bundle's resource folder, beside `repo/` |

`pyenv-stage/` is gitignored. `scripts/ensure-dist.js` makes an empty `pyenv-stage/python` and a placeholder notices file when they are missing, for a development build; `tools/package.py` refuses to release an installer while the notices are the placeholder. The `LENSED_GIT_COMMIT` environment variable names the commit About shows, for a build outside a git checkout.

## Release files

`python tools/package.py <out dir>` writes the release files of one platform from the build outputs, with `<v>` the version of `engine/lensed-cli`:

| File | Holds | Built by |
|---|---|---|
| `lensed_<app version>_x64-setup.exe` | the NSIS installer, copied | `npm run build` in `app/` |
| `lensed_<app version>_aarch64.dmg`, macOS only | `lensed.app`, in a disk image `hdiutil` makes | `npm run build -- --bundles app` in `app/` |
| `lensed-<v>-openfx-<platform>.zip` | `lensed.ofx.bundle/` | `plugins/ofx/test.ps1` or `test.sh` |
| `lensed-<v>-nuke-<platform>.zip`, Windows only | `lensed/`: the Nuke panel files of `plugins/nuke/` and `lensed.ofx.bundle/` | the same |
| `lensed-<v>-aftereffects-<platform>.zip`, Windows only | `lensed/`: `lensed.aex` and `Resources/`, without gallery previews | `plugins/ae/build.ps1` |
| `lensed-<v>-cli-<platform>.zip` | `lensed/`: `lensed.exe` or `lensed`, `kernels/`, and `lenses/` without gallery previews | `cargo build --release -p lensed-cli` |
| `SHA256SUMS-<platform>.txt` | the SHA-256 of each file, as `sha256sum -c` reads it | |

- `<platform>` is `windows-x64`, `linux-x64`, or `macos-arm64`.
- On Linux the plugin binary `lensed.ofx` and the command line `lensed` are stripped (`strip --strip-unneeded`) as they are packaged.
- `tools/package.py` refuses a working copy whose lens folder is not the public source set, and a build output whose lens folder holds a file the checkout's own `lenses/` does not. `--allow-private` packages anyway, for a build that is not released.
- `tools/package.py` refuses an installer or disk image whose staged Python carries an FFmpeg build with GPL components (for example `--enable-libx264`) unless `--gpl-ffmpeg` is passed, and refuses one with nonfree components, with no readable configuration, whose libraries need a license text `tools/licenses/` lacks, that carries a library or an enabled external library `tools/notices.py` does not name, or whose PyAV wheel carries no `FFmpeg-SOURCE.txt` naming the FFmpeg source and configure line; `--allow-private` lifts only these last three.
- `python tools/check_release_files.py <out dir>` reads the files written and checks the lens paths in each: the zips directly, the installer with 7-Zip where it is present, the disk image mounted with `hdiutil`, else through the app's resource folder. It reads the FFmpeg libraries the installer or disk image carries the same ways and fails one whose build carries GPL components unless `--gpl-ffmpeg` is passed, or nonfree components.
- Each zip also holds `LICENSE`, `NOTICE`, and `THIRD_PARTY_NOTICES.txt`: the OpenFX license, for the plugin, and the license files of every crate the binary links, from `cargo tree` and `cargo metadata`.
- The Nuke panel zip's `lensed/` folder holds the panel and the bundle side by side, and the one folder on Nuke's plugin path gives Nuke both (`bundle_dir` in `lensed_nuke.py`).
- The command line finds `kernels/` beside its executable.

## Known limits

- `app/dist/index.html` is a placeholder for Tauri's `build.frontendDist`, and the shell opens its own server's URL. The folder is gitignored.
- A host can set a DLL directory (`SetDllDirectoryW`) that its child processes inherit. Nuke 17 sets its install folder, which holds its own `tbb12.dll` and `tbbmalloc.dll`; a sidecar started under it fails to initialize usd-core's `usd_ms.dll` and loses EXR and USD. The shell resets the DLL directory before it starts the sidecar (`clear_inherited_dll_directory` in `src-tauri/src/lib.rs`).
- Remote debugging is on in a debug build, and in a release build only when the `LENSED_REMOTE_DEBUG` environment variable is set. The variable may name the port.
- Remote debugging is the DevTools Protocol of WebView2 on Windows and the WebKit inspector protocol on Linux. On macOS the page is inspected from Safari.
- On Linux the sidecar's environment interpreter is a symbolic link to the base interpreter of the machine that made the environment.
- The macOS app is checked on Apple silicon, run from its disk image: the native viewport, and the sidecar's USD, video, and EXR routes.
- The macOS app is signed ad hoc and not notarized, so Gatekeeper refuses its first launch until it is allowed in System Settings, Privacy and Security.
- A Developer ID signature and notarization of the macOS app also need the Python libraries in its resources signed.
- The packaged Python is built for the architecture of the packaging machine. Another Windows machine needs its own Visual C++ runtime for the native wheels (NumPy, SciPy, OpenImageIO, usd-core, PyAV, OpenColorIO) and, if it lacks WebView2, the Evergreen runtime installer alongside the NSIS installer.
- The installer is unsigned. An unsigned NSIS installer shows an unverified publisher warning.
- The development profile builds every dependency at `opt-level` 3 and the app crate at 1.
- WebView2 refuses to start a second app instance on one user data folder with different browser arguments, with `HRESULT 0x8007139F`. A second instance needs its own folder through the `WEBVIEW2_USER_DATA_FOLDER` environment variable.

## Automated verification

The development build and the packaged build are checked over WebView2 remote debugging:

1. Launch the shell.
2. Query `http://127.0.0.1:<debug port>/json` for the page's `webSocketDebuggerUrl`.
3. Drive the page over that CDP WebSocket.

| Check | Confirms |
|---|---|
| Launch | `navigator.gpu` and `requestAdapter()` succeed, the sidecar indicator and `sidecar.available` read connected, and a library rig loads and enumerates ghosts |
| Native render | the Render dialog's Ghost layers preset with a PNG preview, on the Double Gauss rig with every artifact section on: the stage text reads `native:`, and the EXR (66 layers, half) and PNG match the browser path's file in channels, compression, and header attributes (`/api/exr/info`) |
| Native viewport | the test emitter placed by clicking the sources pane's frame, the exposure scrubbed, the primary row toggled, and the viewport switched with the header button and the View menu |

On the GeForce RTX 4080 SUPER (Vulkan), for the native render check:

| | Native | Browser path |
|---|---|---|
| A frame | about 1.4 s (pack 0.27 s, draw and readback 0.12 to 0.3 s, write 0.9 s) | about 1.9 s |
| First frame, with engine creation | 2.4 s | |
| Mono and chromatic STMaps | 0.8 s | 2.7 s |

The STMaps of the two paths agree within 1e-6.

On Linux the checks run over the WebKit inspector's HTTP server:

1. Launch the shell under an X server with `GDK_BACKEND=x11`.
2. Read `http://127.0.0.1:<debug port>/`, which lists the page's socket path, `/socket/<connection>/<target>/WebPage`.
3. Open that WebSocket, wait for the `Target.targetCreated` event of the page target, and send each command inside `Target.sendMessageToTarget`.
4. Evaluate with `Runtime.evaluate`, then `Runtime.awaitPromise` for a promise.

`app/src-tauri/tests/viewport_equivalence.mjs` runs on Windows only.
