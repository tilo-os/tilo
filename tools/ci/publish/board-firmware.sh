#!/usr/bin/env bash
# Stage rootfs firmware under os/hardware/firmware/BOARD. Only board builds
# read this file. Changes to build-lib.sh date every OCI build in source-date.sh.
set -euo pipefail
. "$(dirname -- "${BASH_SOURCE[0]}")/build-lib.sh"

case ${1:?usage: board-firmware.sh BOARD} in
  x1e80100-*)
    # Local driver exports stay on their originating builder. Never fetch a
    # substitute or pass unrelated files from the export to the build context.
    python3 -B "$repo_root/os/dev/prepare-hardware-profile.py" --check-export \
      --profile "$1" --firmware-dir "${2:-$repo_root/os/hardware/firmware/$1}" ;;
  lenovo-83ed)
    python3 "$repo_root/os/dev/hardware-firmware-artifact.py" import \
      --reference "$(publication TILO_LENOVO_FIRMWARE_REF)" \
      --manifest-sha256 "$(publication TILO_LENOVO_FIRMWARE_MANIFEST_SHA256)" \
      --profile lenovo-83ed --architecture aarch64 --repo "$repo_root" >/dev/null ;;
  orangepi-3b-v2-1)
    TILO_ASSET_OFFLINE=1 bash "$repo_root/os/dev/fetch-orangepi-wifi-firmware.sh" ;;
  apple-j*)
    # The bootloader supplies the device tree. Require an exact registered
    # model before creating the empty firmware build context.
    python3 -I "$repo_root/os/dev/hardware_profile.py" --architecture "$1" >/dev/null
    mkdir -p "$repo_root/os/hardware/firmware/$1" ;;
  lenovo-21n1-lcd|lenovo-21n1-oled|dell-xps13-9345|orangepi-3b-v1-1|orangepi-5|orangepi-5b|orangepi-5-plus|orangepi-5-max|orangepi-5-ultra|nanopi-r6c|nanopi-r6s|nanopc-t6|nanopc-t6-lts|odroid-m1s|odroid-m2|armsom-sige7|quartz64-a|quartz64-b|soquartz-cm4|radxa-cm3-io|rock-3c|radxa-zero-3e|radxa-zero-3w|rock-5a|rock-5b|rock-5b-plus|rock-5t|rock-5c|rock-5-itx|cm3588-nas|coolpi-4b|indiedroid-nova|raspberry-pi-4b|raspberry-pi-400|raspberry-pi-cm4-io|raspberry-pi-5|raspberry-pi-5-d0|raspberry-pi-500)
    # No local OEM files.
    mkdir -p "$repo_root/os/hardware/firmware/$1" ;;
  *) die "no firmware source for the board $1" ;;
esac
