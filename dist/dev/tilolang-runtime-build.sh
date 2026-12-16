#!/usr/bin/env bash
# Build the tilolang runtime binary alone, thin, as dist/dev/nested-session-build.sh builds it:
# against the shared runtime library of the default collection's runtime, the one a nested
# session already runs, so `tilolang dev --build-runtime` swaps in a binary of a few megabytes.
#
# A thin binary is of use only with the exact libruntime_dylib.so of its build graph. That library
# travels beside the binary, so the tool can check it is the one the session runs.
#
# Usage:
#   dist/dev/tilolang-runtime-build.sh [--apps] [OUT]
#                                     build into OUT (replaced), by default the target
#                                     directory's tilolang-runtime. With --apps, the default
#                                     collection's native apps are built in the same graph and
#                                     their programs put beside the runtime, as a session that
#                                     installs them needs them (dist/dev/nested-session-build.sh).

set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)
with_apps=
if [[ ${1:-} == --apps ]]; then with_apps=1; shift; fi
(($# <= 1)) || { echo "usage: tilolang-runtime-build.sh [--apps] [OUT]" >&2; exit 2; }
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
native_packages=$(python3 tools/apps/app_release.py --collection default --native-packages | xargs)
build_packages=tilolang-process
[[ -z $with_apps ]] || build_packages="$build_packages $native_packages"
# The connector answers from a recording in a development build, so a walk of it asks no network
# and proves the sandbox holds. `APP_FEATURES` is the build's hook for a feature a release never
# turns on; the release packaging (`dist/apps/package-apps.sh`) passes none.
INCLUDE_PACKAGES=$native_packages BUILD_PACKAGES=$build_packages \
    TARGET_DIR=$target PROFILE=thin-dev \
    APP_FEATURES=tilo-youtube-engine/recorded \
    os/scripts/build-thin-apps.sh

rm -rf "$out"
mkdir -p "$out"
# Cached artifacts can belong to the build worker. Keep their modes and times,
# leaving the staged files owned by the account assembling this bundle.
cp --preserve=mode,timestamps "$target/thin-dev/tilolang-process" "$target/thin-dev/libruntime_dylib.so" \
    "$target/thin-dev/runtime-engines" "$out/"
# What a runtime bundle baked from this build carries beside the library
# (tools/ci/publish/lounge-apps.sh): the engines it loads and the exact libstd it links.
while IFS= read -r engine; do cp --preserve=mode,timestamps "$target/thin-dev/$engine" "$out/"; done < "$out/runtime-engines"
if [[ -n $with_apps ]]; then
    while IFS= read -r binary; do cp --preserve=mode,timestamps "$target/thin-dev/$binary" "$out/"; done \
        < <(python3 tools/apps/app_release.py --collection default --native-binaries)
fi
needed_std=$(readelf -dW "$out/libruntime_dylib.so" | sed -n 's/.*Shared library: \[\(libstd-[^]]*\)\].*/\1/p')
[[ -n $needed_std ]] || { echo "libruntime_dylib.so links no libstd" >&2; exit 1; }
cp --preserve=mode,timestamps "$(rustc --print target-libdir)/$needed_std" "$out/"
# Which tree made these: the runtime a session swaps in (`tilolang dev --build-runtime`) and
# the `thin-dev` build beside it must be this tree's, and a run that reuses either checks the
# record before it starts (dist/dev/build-provenance.sh).
#
# On t nothing is recorded: the check's key, every file its job read, says which tree made it,
# and the record hashes every file of the tree, which would make each of them an input and
# rebuild the runtime for any commit at all. Whoever takes the build from t records it then.
if [[ ${RUSTC_WRAPPER:-} != /run/t/wrapper && -z ${T_RUN_ID:-} ]]; then
    "$repo_root/dist/dev/build-provenance.sh" write "$out" "$target/thin-dev"
fi
printf 'built the thin tilolang runtime in %s\n' "$out"
