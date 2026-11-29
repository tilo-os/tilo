#!/usr/bin/env bash
# Build the tilolang runtime binary alone, thin, as dist/dev/nested-session-build.sh builds it:
# against the shared runtime library of the default collection's runtime, the one a nested
# session already runs, so `tilolang dev --build-runtime` swaps in a binary of a few megabytes.
#
# A thin binary is of use only with the exact libruntime_dylib.so of its build graph. That library
# travels beside the binary, so the tool can check it is the one the session runs.
#
# Usage:
#   dist/dev/tilolang-runtime-build.sh [OUT]  build into OUT (replaced), by default the target
#                                             directory's tilolang-runtime

set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)
(($# <= 1)) || { echo "usage: tilolang-runtime-build.sh [OUT]" >&2; exit 2; }
out=${1:+$(realpath -m "$1")}
cd "$repo_root"
target=$(realpath -m "${CARGO_TARGET_DIR:-target}")
out=${out:-$target/tilolang-runtime}
# Build scripts fetch their test assets into the build directory; on t the
# sources are read-only.
export TILO_TEST_ASSET_CACHE=${TILO_TEST_ASSET_CACHE:-$target/test-assets}

# The `thin-dev` profile, the one dist/dev/nested-session-build.sh builds the session's apps
# and runtime in: this binary links that build's libruntime_dylib.so, and a session swaps it in
# beside the library it already runs.
# The collection's native apps alone: the runtime resolves against their packages, and the
# interpreted apps, which have none, are never read, so editing one builds nothing again here.
INCLUDE_PACKAGES=$(python3 tools/apps/app_release.py --collection default --native-packages | xargs) \
    BUILD_PACKAGES=tilolang-process \
    TARGET_DIR=$target PROFILE=thin-dev \
    os/scripts/build-thin-apps.sh

rm -rf "$out"
mkdir -p "$out"
cp -p "$target/thin-dev/tilolang-process" "$target/thin-dev/libruntime_dylib.so" \
    "$target/thin-dev/runtime-engines" "$out/"
# What a runtime bundle baked from this build carries beside the library
# (tools/ci/publish/lounge-apps.sh): the engines it loads and the exact libstd it links.
while IFS= read -r engine; do cp -p "$target/thin-dev/$engine" "$out/"; done < "$out/runtime-engines"
needed_std=$(readelf -dW "$out/libruntime_dylib.so" | sed -n 's/.*Shared library: \[\(libstd-[^]]*\)\].*/\1/p')
[[ -n $needed_std ]] || { echo "libruntime_dylib.so links no libstd" >&2; exit 1; }
cp -p "$(rustc --print target-libdir)/$needed_std" "$out/"
# Which tree made these: the runtime a session swaps in (`tilolang dev --build-runtime`) and
# the `thin-dev` build beside it must be this tree's, and a run that reuses either checks the
# record before it starts (dist/dev/build-provenance.sh).
#
# On t nothing is recorded: the check's key, every file its job read, says which tree made it,
# and the record hashes every file of the tree, which would make each of them an input and
# rebuild the runtime for any commit at all. Whoever takes the build from t records it then.
if [[ -z ${T_RUN_ID:-}${T_COMMIT:-} ]]; then
    "$repo_root/dist/dev/build-provenance.sh" write "$out" "$target/thin-dev"
fi
printf 'built the thin tilolang runtime in %s\n' "$out"
