"""Packages the OpenFX bundle as an Alchemist extension archive (an ofx_pack item).

Usage: python3 plugins/ofx/alchemist/package.py <bundle dir> <output zip> [--target <rust target triple>]

The archive holds, at its root, extension.json (from this folder), THIRD_PARTY_NOTICES.txt, and lensed.ofx.bundle.
THIRD_PARTY_NOTICES.txt carries the OpenFX license and the license files of every crate lensed-ffi links on the target, from cargo tree and cargo metadata.
The script prints the archive's size and SHA-256, the two values a signed registry item of the archive carries.
docs/PLUGINS.md (Alchemist) describes the archive and the item.
"""

import argparse
import hashlib
import json
import os
import subprocess
import sys
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
ENGINE = REPO / "engine"
LICENSE_PREFIXES = ("license", "licence", "copying", "notice", "copyright")


def host_target():
    out = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True).stdout
    return next(line.split(": ", 1)[1] for line in out.splitlines() if line.startswith("host: "))


def linked_crates(target):
    # Crates lensed-ffi links on the target: normal dependencies only, not build or dev dependencies.
    out = subprocess.run(
        ["cargo", "tree", "-p", "lensed-ffi", "-e", "normal", "--prefix", "none", "--no-dedupe", "--target", target, "--format", "{p}"],
        cwd=ENGINE, capture_output=True, text=True, check=True,
    ).stdout
    names = set()
    for line in out.splitlines():
        parts = line.split()
        if len(parts) >= 2:
            names.add((parts[0], parts[1].lstrip("v")))
    return names


def notices(target):
    meta = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1"], cwd=ENGINE, capture_output=True, text=True, check=True).stdout)
    workspace = set(meta["workspace_members"])
    wanted = linked_crates(target)
    sections = []
    openfx = HERE.parent / "third_party" / "openfx" / "LICENSE"
    sections.append("OpenFX headers (plugins/ofx/third_party/openfx), BSD 3-Clause\n\n" + openfx.read_text(encoding="utf-8").strip())
    missing = []
    for pkg in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
        if pkg["id"] in workspace or (pkg["name"], pkg["version"]) not in wanted:
            continue
        folder = Path(pkg["manifest_path"]).parent
        texts = []
        for f in sorted(folder.iterdir()):
            if f.is_file() and f.name.lower().startswith(LICENSE_PREFIXES):
                texts.append(f"--- {f.name}\n\n" + f.read_text(encoding="utf-8", errors="replace").strip())
        if not texts:
            missing.append(pkg["name"])
        header = f"{pkg['name']} {pkg['version']}, {pkg.get('license') or 'license not declared'}"
        if pkg.get("repository"):
            header += f"\n{pkg['repository']}"
        sections.append(header + "\n\n" + ("\n\n".join(texts) if texts else "(the crate ships no license file; its declared license is above)"))
    text = "Third party software in the Lensed OpenFX plugin\n\n" + ("\n\n" + "=" * 78 + "\n\n").join(sections) + "\n"
    return text, missing


def add_tree(archive, root, prefix):
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames.sort()
        for name in sorted(filenames):
            if name == ".DS_Store":
                continue
            path = Path(dirpath) / name
            arcname = prefix + "/" + path.relative_to(root).as_posix()
            info = zipfile.ZipInfo(arcname, date_time=(1980, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            # Executable bits survive extraction on macOS and Linux.
            info.external_attr = (path.stat().st_mode & 0o777 | 0o100000) << 16
            archive.writestr(info, path.read_bytes())


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("bundle", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--target", default=None)
    args = parser.parse_args()

    manifest = json.loads((HERE / "extension.json").read_text(encoding="utf-8"))
    bundle_name = manifest["ofx"]["bundle"]
    if args.bundle.name != bundle_name or not args.bundle.is_dir():
        sys.exit(f"{args.bundle} is not a {bundle_name} folder")
    arch_dirs = [d.name for d in (args.bundle / "Contents").iterdir() if d.is_dir() and d.name != "Resources"]
    if not arch_dirs:
        sys.exit(f"{args.bundle} holds no Contents/<arch> binary folder")

    text, missing = notices(args.target or host_target())
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(args.output, "w", zipfile.ZIP_DEFLATED) as archive:
        for name, data in (("extension.json", (HERE / "extension.json").read_bytes()), ("THIRD_PARTY_NOTICES.txt", text.encode("utf-8"))):
            info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = 0o100644 << 16
            archive.writestr(info, data)
        add_tree(archive, args.bundle, bundle_name)

    data = args.output.read_bytes()
    print(f"archive  {args.output}")
    print(f"item     @{manifest['namespace']}/{manifest['slug']} {manifest['version']} ({', '.join(arch_dirs)})")
    print(f"size     {len(data)}")
    print(f"sha256   {hashlib.sha256(data).hexdigest()}")
    if missing:
        print(f"note     crates with no license file, listed by declared license only: {', '.join(missing)}")


if __name__ == "__main__":
    main()
