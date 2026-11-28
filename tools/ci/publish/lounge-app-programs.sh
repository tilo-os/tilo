#!/usr/bin/env bash
# The programs lounge-apps.sh packs the Lounge's apps with, built apart from the
# packing: the launcher each app's process starts in, the tilolang process
# beside the server, the installer, the runtime bundler, and the tilolang
# command and standard library compiler the packages are built with. None of
# them needs the thin tilolang runtime or the font catalog the packing reads,
# so a check of this build starts at once instead of after those, and the
# packing that waits for all three is a minute of copying and signing.
# usage: lounge-app-programs.sh OUT [PROFILE]
set -euo pipefail
. "$(dirname -- "${BASH_SOURCE[0]}")/lib.sh"
usage='usage: lounge-app-programs.sh OUT [PROFILE]'
out=${1:?$usage}
profile=${2:-release}
cd "$repo_root"
target=${CARGO_TARGET_DIR:-$repo_root/target}
case $profile in
  release)
    # As the image's programs are linked (lounge-binaries.sh): thin LTO keeps
    # the build inside the memory a check's machine has.
    export CARGO_PROFILE_RELEASE_LTO=thin CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
    launcher_features=() ;;
  lounge-check) launcher_features=(--features dev-overrides) ;;
  *) die "unknown profile $profile: release or lounge-check" ;;
esac
# The launcher on a build of its own where it has features: its `dev-overrides`
# enables package-store's, which one build would unify into the server's
# programs. The tilolang command and the standard library compiler are the
# release's own build (dist/dev/nested-session-build.sh builds them the same
# way), and the tilolang process beside the server is not a thin one.
launcher_program=(-p launcher --bin tilo-launcher)
if [ "${#launcher_features[@]}" -gt 0 ]; then
  cargo build --locked --profile "$profile" "${launcher_program[@]}" "${launcher_features[@]}"
  launcher_program=()
fi
# Everything else in one build: one graph, and every unit the job's width allows
# compiled at once, where three builds in turn waited on each other.
cargo build --locked --profile "$profile" "${launcher_program[@]}" \
  -p install --bin tilo-install \
  -p tilo-runtime-bundle --bin tilo-runtime-bundle -p tilolang-process --bin tilolang-process \
  -p tilolang-cli --bin tilolang -p tilolang --bin tilolang-std
rm -rf "$out"
mkdir -p "$out"
for bin in tilo-launcher tilolang-process tilo-install tilo-runtime-bundle tilolang tilolang-std; do
  cp "$target/$profile/$bin" "$out/"
done
