# Lens packs

A lens pack is a zip of rig files with their gallery previews, a manifest, a license, and a readme, installed into a lens folder that Lensed reads. Lens packs are data licensed separately from Lensed, under the license each pack carries.

The crate `engine/lensed-library` holds the folders, references, manifest, install, verify, and remove; the command line, the desktop app's routes, and the C ABI call it. `host/py/lensed_host/lenslib.py` holds the same folders, references, manifest reading, and listings in Python, without install, verify, and remove, for `serve.py` and the Nuke panel.

## Folders

Lensed reads lenses from three kinds of folder, searched in this order.

| Order | Folder | Where | Written by Lensed |
|---|---|---|---|
| 1 | Built in | the `lenses/` folder each host ships (beside the `lensed` binary for the command line) | no |
| 2 | Studio | each folder of `LENSED_LENS_PATH`, separated by `;` on Windows and `:` elsewhere | only by `lensed pack install --to` and `lensed pack remove --from` |
| 3 | User | Windows `%APPDATA%\Lensed`, macOS `~/Library/Application Support/Lensed`, Linux `$XDG_DATA_HOME/lensed` (`~/.local/share/lensed` when the variable is not set) | yes |

A user folder whose variable is not set (`APPDATA`, `HOME`) is skipped. Studio and user folders share one layout:

```
<folder>/
  packs/
    <pack id>/                  one installed pack
      lensed-pack.json
      LICENSE.txt
      README.md
      lenses/*.json
      previews/<v>/<hash>.webp
      presets/*.lens.json       optional
      scenes/*.lensedscene.json optional
  lenses/                       the user's own lenses ("My lenses"), user folder only
  thumbs/<v>/<hash>.webp        previews rendered on this machine, user folder only
```

- Names that start with a dot are skipped everywhere.
- The first folder that holds a pack id is the one used; a later folder with the same id lists the pack as shadowed.
- One version of a pack id is installed in a folder at a time.

## References

A reference names a lens the same way on every machine.

| Lens | Reference | Example |
|---|---|---|
| Built in | the path under the built in `lenses/` | `lookalike/x/x.50mm.json` |
| Pack | `pack:<pack id>/<path under the pack's lenses/>` | `pack:example.anamorphic-a/anamorphic-a.50mm.json` |
| User | `user:<path under the user lenses/>` | `user:my-tweak.lens.json` |

- A pack id is 3 to 64 characters of `a` to `z`, `0` to `9`, `.`, and `-`, starting with a letter or digit and not ending with `.`.
- File names in a pack are lower case: `a` to `z`, `0` to `9`, `.`, `_`, and `-`. A pack reference is read without case.
- A reference with a `..` or `.` part, an absolute path, a drive letter, a colon, or a backslash is refused before any file is read.
- A file the manifest names in `aliases` resolves to the file it points to.
- A scene document's `rig.path` and the command line's `--rig` take a pack or user reference in place of a file path.

A pack reference whose pack is in no folder is refused, never replaced by another lens:

```
lensed: lens pack example.anamorphic-a is not installed (lens anamorphic-a.50mm.json). Install it, or add its folder to LENSED_LENS_PATH.
```

Every lens of a pack carries `meta.pack` with the pack's `id`, `name`, and `version`, and keeps it in every copy made from it: a scene's inline rig, a host's rig file, and the `lensed:rig` attribute of an exported EXR.

## Pack format

The zip holds one top folder named by the pack id, so extracting it into `<folder>/packs/` installs it.

```
example.anamorphic-a-1.2.0.zip
  example.anamorphic-a/
    lensed-pack.json
    LICENSE.txt
    README.md
    lenses/anamorphic-a.25mm.json
    previews/v3/3f1c0e9a7b2d4c11.webp
```

The manifest, `lensed-pack.json`:

```json
{
  "lensedPack": 1,
  "id": "example.anamorphic-a",
  "name": "Example Anamorphic",
  "version": "1.2.0",
  "author": "Example",
  "license": "LICENSE.txt",
  "licenseLine": "Licensed under the terms of LICENSE.txt.",
  "requires": { "lensed": "0.1.0", "rig": 1 },
  "readme": "README.md",
  "previewVersion": "v3",
  "lenses": [
    { "file": "anamorphic-a.25mm.json", "name": "Anamorphic A 25mm", "sha1": "3f1c0e9a7b2d4c11", "preview": "previews/v3/3f1c0e9a7b2d4c11.webp" }
  ],
  "presets": [],
  "scenes": [],
  "aliases": { "anamorphic-a-old.25mm.json": "anamorphic-a.25mm.json" }
}
```

| Field | Meaning |
|---|---|
| `lensedPack` | Manifest format version; a build that reads an older one refuses the pack. |
| `id`, `name`, `version` | Pack id, display name, and a version of three numbers. |
| `author` | Who made the pack. |
| `license`, `licenseLine` | The license file at the top of the pack, and one line hosts show beside the pack. The license file is not hashed. |
| `requires.lensed` | Lowest Lensed version that reads the pack. |
| `requires.rig` | Highest rig schema version among the pack's lenses; a build with a lower `RIG_VERSION` refuses the pack. |
| `readme` | The readme file at the top of the pack. |
| `previewVersion` | The gallery preview version the previews were rendered at. |
| `lenses[].file` | Path under `lenses/`. |
| `lenses[].name` | Display name. |
| `lenses[].sha1` | First 16 hex digits of the SHA-1 of the file's bytes, the name of its preview. |
| `lenses[].preview` | `previews/<previewVersion>/<sha1>.webp`, when the pack ships the preview. |
| `presets`, `scenes` | Files under `presets/` (`.lens.json`) and `scenes/` (`.lensedscene.json`). |
| `aliases` | Old file name to current file name. |

## Install and verify

Install and verify run the same checks. Entry names, types, and sizes are checked before any entry is read.

| Check | Rule |
|---|---|
| Entry names | Relative, forward slashes, no `.` or `..` part, no drive letter, colon, or leading slash, all under one top folder equal to the pack id, no two names equal ignoring case. |
| Entry kinds | Files and folders only; a symbolic link (by its unix mode in a zip), junction, or other entry refuses the pack. |
| Zip entries | Stored or deflate, not encrypted. |
| File types | `.json`, `.webp`, `.txt`, `.md` only. |
| Files | The manifest, the license, the readme, and the files the manifest lists under `lenses/`, `previews/`, `presets/`, `scenes/`; any other file refuses the pack. |
| Lens files | The hash the manifest lists, valid JSON with a `lens`, `meta.pack.id` equal to the pack id, schema version at most `requires.rig`, and the rig normalizes (which migrates it). Files are not rewritten. |
| Previews | RIFF and WEBP magic, named by the hash of a listed lens. |
| Manifest | Format version, id, version, and requirements this build reads; every listed file present. |

| Limit | Value |
|---|---|
| Entries | 2,000 |
| Lens, preset, scene, manifest, license, or readme file | 10 MiB |
| Preview | 1 MiB |
| Unpacked total | 100 MiB |
| Unpacked to packed ratio of an entry of 64 KiB or more | 100 to 1 |

An install writes into `packs/.staging-<token>/` while it reads, renames the installed version to `packs/.old-<id>-<token>/`, renames the staged folder to `packs/<id>/`, and deletes the old one. A failure deletes the staging folder and leaves the installed version in place. The next install puts back an old folder that has no pack in its place, and deletes staging and old folders older than one hour.

Remove deletes `packs/<id>/` of one folder and nothing else; the user's own lenses and previews stay.

`lensed pack install` and `lensed pack verify` read a `.zip` file or an extracted pack folder.

## Command line

| Command | Does |
|---|---|
| `lensed pack install <zip or folder> [--to <folder>] [--json]` | Installs a pack into the user folder, or into the folder given; `--json` prints `{id, name, version, lenses, dir, replaced, summary}`. |
| `lensed pack list [--json]` | Lists every installed pack: id, version, name, lens count, folder kind, folder, and shadowed or unusable packs. |
| `lensed pack remove <pack id> [--from <folder>] [--json]` | Removes a pack from the user folder, or from the folder given; `--json` prints `{id, name, version, summary}`. |
| `lensed pack verify <zip, folder, or pack id>` | Runs the install checks on a pack without installing it, or on an installed pack. |
| `lensed lenses [--json]` | Lists every lens of every folder: reference, name, source, and path. |
| `lensed lenses --menu [--json]` | Lists the pack and user lenses as the Lens menus of the plugins list them: reference, label, and path. |
| `lensed render --rig <file or reference>` | Renders a rig given by path or by reference. |

Each command exits 0 on success and 1 on any error, with the message on standard error after `lensed: `.

| Message | When |
|---|---|
| `Installed <name> <version> (<n> lenses) into <folder>` | An install succeeded; `, replacing <version>` follows when it replaced one. |
| `lens pack <id> <version> refused:` and one finding per line | A pack failed a check. |
| `lens pack <id> is not installed (lens <file>). Install it, or add its folder to LENSED_LENS_PATH.` | A reference names a pack in no folder. |
| `lens pack <id> <version> has no lens <file>. Install the version of the pack that has it.` | The installed version of the pack does not list the lens. |

## Hosts

| Host | Lists | Installs | References |
|---|---|---|---|
| Desktop app and `serve.py` | the pack lenses in one library group per pack after the built in groups, then My lenses; the Lens packs panel | File > Install Lens Pack... (desktop app), Install in the library or the Lens packs panel, or a `.zip` dropped on the window; Remove on a pack installed in the user folder | `rig.meta.file` of the session; a scene's `rig.path` |
| OpenFX plugin | the pack lenses in the Lens choice after the bundle's lenses | no | `lensRef`, a hidden string parameter |
| After Effects plugin | the pack lenses in the Lens choice after the plugin's lenses | no | the rig file of the rig state |
| Nuke panel | the pack lenses in the Lens dropdown after the bundle's lenses | no; Lensed > Show lens packs folder opens the folder a zip is extracted into | the `rig` knob, and `lensRef` of the inner node |
| Command line | `lensed lenses` | `lensed pack install` | `--rig`, and a scene's `rig.path` |

- The OpenFX and After Effects plugins list the packs installed when the host loaded them; the Nuke panel lists them again with Lensed > Refresh lens library.
- A host that renders a reference whose pack is not installed fails with "Lensed: " and the message of References; the After Effects plugin passes the layer through and names the pack in its Warnings rows (`docs/PLUGINS.md`, After Effects plugin).
- The app opens a scene file whose pack is not installed from its inline rig, and the status line adds "Lens from <pack name> <version>, which is not installed."
- The app's previews of pack lenses come from the pack; a preview the app renders for a pack or user lens goes to `thumbs/<v>/` of the user folder.
- A page with no `serve.py` lists no packs and shows no Install or Packs button.

### Desktop app and `serve.py`

| Control | Where | Does |
|---|---|---|
| Install Lens Pack... | File menu of the desktop app (menu id `install-pack`) | Opens the shell's dialog for a `.zip` and installs the pack, as Install does. |
| Install | library header, Lens packs panel header | Chooses a lens pack zip (the shell's dialog in the desktop app, a file input in a browser) and installs it into the user folder. |
| Packs | library header | Opens the Lens packs panel. |
| Pack | library filters, while a pack lens is listed | Shows only the lenses of one pack. |
| pack | library rows and gallery cards | Marks a pack lens; its tooltip names the pack and version. |
| license | library detail strip | The license line of the pack of the lens in the rig. |
| Readme | Lens packs panel row | Shows or hides the pack's readme as plain text. |
| Remove | Lens packs panel row, library pack group | Asks "Remove <name> <version> from the user lens folder?" (Remove or Cancel), then removes a pack that is in the user folder and in use. |
| read only | Lens packs panel row | Marks a pack in a studio folder in place of Remove. |
| shadowed | Lens packs panel row | Marks a copy of a pack that an earlier folder also holds. |
| Open folder | Lens packs panel header, desktop app only | Opens `packs/` of the user folder in the file manager, making it when it is missing. |

The Lens packs panel lists every pack of `GET /api/packs` in search order: name, version, author, lens count, folder kind (user folder or studio folder, the folder's path as its tooltip), the license line, and `unusable` with the reason as its tooltip for a pack that does not read. Under the list it shows the folders searched.

After an install or a remove the status line shows the summary of the route (`Installed <name> <version> (<n> lenses)`, `, replacing <version>` when it replaced one, or `Removed <name> <version>`), or the refusal; the library and the panel list the packs again.

| Route | Does |
|---|---|
| `GET /api/lenses` | Lists the pack and user lenses after the built in ones, each with `ref`, `root`, `rootPath`, and `pack`. |
| `GET /api/lenses/file?ref=` | Returns the lens file a reference names. |
| `GET /api/packs` | Returns `{packs, roots, user}`; each pack is `{id, name, version, author, licenseLine, lenses, root, rootPath, dir, shadowed, error}`, the last two only when they apply. |
| `GET /api/packs/readme?id=&root=` | Returns `{id, name, version, file, text}`, the readme of the pack in the folder `root` (a `rootPath`), or of the copy in use. |
| `POST /api/packs/install` | Installs the zip of the body into the user folder; at most 100 MiB. |
| `POST /api/packs/remove {id}` | Removes a pack from the user folder; a pack used from a studio folder is refused. |

`serve.py` installs and removes through `engine/target/release/lensed` and answers 404 without it.

| C ABI call | Does |
|---|---|
| `lensed_lens_menu(builtin_dir, ...)` | Lists the pack and user lenses, one line per lens: reference, label, and file separated by tabs. |
| `lensed_lens_resolve(builtin_dir, reference, ...)` | Returns the file a reference names; a pack that is not installed is `LENSED_NOT_FOUND` with the message in `lensed_last_error`. |

## Test fixture

`tests/fixtures/packs/lensed-test.fixture/` is an installed pack of one lens, a copy of `lenses/tessar-1902.50mm.json` with `meta.pack` added, at rig schema 1. `tests/fixtures/packs/lensed-test.fixture-1.0.0.zip` is the same pack as a zip, with its gallery preview. Both are part of this repository under its license. The tests of `engine/lensed-library` and `engine/lensed-cli` install, verify, resolve, render, and remove it.

No other file of the repository holds a lens with `meta.pack`; `tests/lenses.test.js` checks `lenses/`.
