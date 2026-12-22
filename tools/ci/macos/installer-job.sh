#!/usr/bin/env bash
# A Mac host has no /target overlay. t places dependencies in given-target
# beside the job's writable build directory. Write new outputs under CARGO_TARGET_DIR.
set -euo pipefail
stage=${1:?installer stage}
arch=${2:?architecture}
given="$(dirname "${CARGO_TARGET_DIR:?}")/given-target"
input="$given/macos/$arch"
out="$CARGO_TARGET_DIR/macos/$arch"

if [[ $stage == sign ]]; then
  source tools/ci/imager-release/version.sh require-tag
else
  source tools/ci/imager-release/version.sh
fi

case "$stage" in
  package)
    bash apps/imager/packaging/package-macos.sh "$arch" "${TILO_IMAGER_BINARY:-$input/build/imager}" "$out/package"
    ;;
  install)
    bash apps/imager/packaging/macos/verify-dmg.sh "$arch" "$input/package/tilo-imager-macos-$arch.dmg" "$out/install"
    ;;
  release)
    export TILO_RELEASE_CATALOG="$given/imager-release/catalog/tilo-installer-catalog-v2.json"
    [[ -s $TILO_RELEASE_CATALOG ]] || { echo "Missing installer catalogue: $TILO_RELEASE_CATALOG" >&2; exit 1; }
    bash tools/ci/macos/build-imager.sh "$arch" "$out/release-build"
    bash apps/imager/packaging/package-macos.sh "$arch" "$out/release-build/imager" "$out/release-package"
    ;;
  sign)
    bash tools/ci/macos/sign-imager.sh "$arch" "$input/release-build" "$input/release-package" "$out/signed"
    ;;
  *) echo "Unknown macOS installer stage: $stage" >&2; exit 2 ;;
esac
