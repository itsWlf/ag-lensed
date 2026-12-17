#!/usr/bin/env bash
# Builds the C ABI, the C test, the OpenFX bundle, and the test host on macOS or Linux, then checks each against lensed render of the same scene.
# It runs the checks of test.ps1, the Windows script, with the system C compiler in place of MSVC.
# Usage: bash plugins/ofx/test.sh [--skip-build]
# Everything is written under plugins/ofx/build; the bundle is plugins/ofx/build/cmake/lensed.ofx.bundle.

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
engine="$repo/engine"
build="$here/build"
release="$engine/target/release"
mkdir -p "$build"

skip_build=0
if [ "${1:-}" = "--skip-build" ]; then skip_build=1; fi

step() { echo "== $*"; }

# The static library and the bundle share one macOS deployment target.
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"

if [ "$skip_build" = 0 ]; then
  step 'cargo build (lensed-ffi, lensed-cli, reference example)'
  (cd "$engine" && cargo build --release -p lensed-ffi -p lensed-cli && cargo build --release -p lensed-ffi --example reference)
fi
lensed="$release/lensed"
reference="$release/examples/reference"

# Beauty sum of a lensed render, from its --stats file.
beauty_sum() {
  local name="$1"
  shift
  local out="$build/$name"
  (cd "$repo" && "$lensed" render "$@" --out "$out" --layers primary --stats "$out/stats.json" >&2)
  python3 -c 'import json, sys; print(repr(json.load(open(sys.argv[1]))["layers"]["beauty"]["sum"]))' "$out/stats.json"
}

step 'C test: the Double Gauss with one emitter through lensed.h'
rig="$build/emitter_rig.json"
"$reference" gate-rig emitter "$rig"
sum="$(beauty_sum ref-emitter --rig "$rig" --emitter 6,4,24,0.3 --frame 3)"
echo "lensed render beauty sum: $sum"
cc -O2 -Wall -Wextra -I"$engine/lensed-ffi/include" "$engine/lensed-ffi/tests/c/lensed_test.c" -o "$build/lensed_test" -L"$release" -llensed_ffi -Wl,-rpath,"$release" -lm
(cd "$repo" && "$build/lensed_test" "$rig" "$sum")

step 'OpenFX bundle and test host'
cmake_dir="$build/cmake"
if [ "$skip_build" = 0 ]; then
  cmake -S "$here" -B "$cmake_dir" -DCMAKE_BUILD_TYPE=Release
  cmake --build "$cmake_dir"
fi
bundle="$cmake_dir/lensed.ofx.bundle"

# The bundle ships the lens files of the repository alone, never those of a collection folder a working copy links to.
lenses="$bundle/Contents/Resources/lenses"
tracked="$build/tracked_lenses.txt"
(cd "$repo" && git ls-files lenses 2>/dev/null || true) | sort > "$tracked"
# A copy of the repository that git does not track, such as an export, is checked against the lens files it holds.
if [ ! -s "$tracked" ]; then
  (cd "$repo/lenses" && find . -type f | sed 's|^\./|lenses/|') | sort > "$tracked"
fi
shipped="$(cd "$lenses" && find . -type f | sed 's|^\./|lenses/|' | sort)"
extra="$(comm -23 <(echo "$shipped") "$tracked")"
if [ -n "$extra" ]; then
  echo "the repository does not track $(echo "$extra" | wc -l) of the bundle's lens files, the first $(echo "$extra" | head -1)" >&2
  exit 1
fi
echo "bundle lenses: $(echo "$shipped" | wc -l) files, all tracked"

step 'Test host: two bright discs through the bundle'
# The disc rig is the Double Gauss with the ghost energy cull off, so ghosts of a source near the frame edge stay visible for the tracking case.
dgauss="$build/discs_rig.json"
python3 -c 'import json, sys; d = json.load(open(sys.argv[1], encoding="utf-8")); d["ghosts"]["minEnergy"] = 0; json.dump(d, open(sys.argv[2], "w", encoding="utf-8"), indent=2)' "$repo/lenses/dgauss.50mm.json" "$dgauss"
discs="$build/discs"
threshold=4
frame=7
"$reference" discs "$dgauss" 960 640 "$threshold" "$frame" "$discs"
sum="$(beauty_sum ref-discs "$discs/discs.lensedscene.json")"
echo "lensed render beauty sum: $sum"
# The test host sees the fixture pack in a studio folder of its own, and a user folder of its own that is empty, never this machine's.
pack_root="$build/packroot"
user_data="$build/home"
rm -rf "$pack_root" "$user_data"
mkdir -p "$pack_root/packs" "$user_data"
cp -R "$repo/tests/fixtures/packs/lensed-test.fixture" "$pack_root/packs/"
LENSED_LENS_PATH="$pack_root" HOME="$user_data" XDG_DATA_HOME="$user_data"   "$cmake_dir/lensed_ofx_testhost" "$bundle" "$discs/discs.raw" "$dgauss" "$threshold" "$frame" "$sum"

echo 'plugins/ofx/test.sh: all checks passed'
