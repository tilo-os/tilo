#!/usr/bin/env bash
# Run only in a fresh ARM64 development assembler VM. Keep both the kernel
# and the RPM database updated by the developer tools separate from the
# standard 4 KiB image. The desktop can compile while these layers build.
set -euo pipefail
os=/target/os/aarch64
export TILO_KERNEL_REF=localhost/tilo-kernel:local
kernel=$(podman pull -q oci-archive:/target/kernel-apple-16k/image.oci.tar)
podman tag "$kernel" "$TILO_KERNEL_REF"
for layer in kernel system trust; do
  bash os/image/build-layer.sh layer "$layer" aarch64 "$os/layers/$layer"
done
bash tools/ci/publish/os-image.sh board-packages aarch64 "$os/layers/trust/full" "$os/apple-packages"
