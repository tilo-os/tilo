#!/usr/bin/env bash
# Only in an isolated preview guest. Use the release layer recipes unchanged,
# but consume a disposable runtime and export only the preview layout.
set -euo pipefail
arch=${1:?usage: preview.sh ARCH OUT}
out=${2:?}
os=/target/os/$arch
layer=$os/release-layers/image
if [[ -n ${TILO_OS_BOARD:-} ]]; then
  layer=$os/board-layers/$TILO_OS_BOARD/image
fi
ln -sT "$os/preview-payload" "$os/release-payload"
bash os/image/build-layer.sh layer image "$arch" "$layer"
bash os/image/build-layer.sh compose "$arch" "$out"
