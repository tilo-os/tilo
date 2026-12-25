#!/usr/bin/env bash
# A whole development system for a spare SD card or external SSD. Never emit a live
# installer catalogue entry or a release receipt for these bytes.
set -euo pipefail
medium=${1:?usage: board-media.sh sd|usb BOARD BOARD_OUTPUT OUT KERNEL_INPUT}
board=${2:?}
input=${3:?}
out=${4:?}
kernel=${5:?missing kernel input}
[[ $board =~ ^[a-z0-9-]+$ && $(<"$input/board") == "$board" ]] ||
  { echo "wrong board disk for $board" >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/esp"
raw="tilo-dev-$board.img"
qemu-img convert -f qcow2 -O raw "$input/disk/disk.qcow2" "$work/$raw"
sources=()
config=
case "$medium" in
  usb)
    python3 -I os/dev/board_boot.py "$board" "$work/esp" "$work/$raw" "$kernel"
    ;;
  sd)
    python3 -I os/dev/sd-boot.py "$board" "$work/esp" --verify-disk "$work/$raw" "$kernel"
    config=$(python3 -I os/dev/sd-boot.py --rockchip-config "$board")
    ;;
  *) echo "unknown board medium: $medium" >&2; exit 1 ;;
esac

if [[ -n $config ]]; then
  loader=$input/disk/rockchip
  grep -Fxq "config $config" "$loader/pins.sha256" || { echo "wrong loader for $board" >&2; exit 1; }
  python3 -I os/dev/install-rockchip-loader.py --verify-only "$work/$raw" \
    "$loader/idbloader.img" "$loader/u-boot.itb"
  sources=("$loader/pins.sha256")
  source_archive() {
    local pin=$1 digest
    [[ $# == 2 && -f $2 ]] || { echo "expected one source archive for $pin" >&2; exit 1; }
    read -r digest _ < <(sha256sum "$2")
    grep -Fxq "$pin $digest" "$loader/pins.sha256" || { echo "wrong source for $pin" >&2; exit 1; }
    sources+=("$2")
  }
  if [[ $board == orangepi-5b || $board == odroid-m1s ]]; then
    source_archive overlay "os/dev/$board-uboot.sh"
  fi
  source_archive license "$loader/LICENSE.rkbin"
  source_archive u-boot "$loader"/u-boot-*.tar.gz
  source_archive tfa "$loader"/arm-trusted-firmware-*.tar.gz
elif [[ $medium == sd ]]; then
  # Get the exact source name from the pinned binary package. The asset
  # manifest authenticates both downloads before either enters this build.
  cache=${TILO_GITHUB_ASSET_CACHE:-os/external-assets/cache}/boards
  binary=("$cache"/uboot-images-armv8-*.noarch.rpm)
  [[ ${#binary[@]} == 1 ]]
  bash os/dev/cache-github-assets.sh --boards "${binary[0]##*/}"
  source_rpm=$(rpm -qp --qf '%{SOURCERPM}' "${binary[0]}")
  [[ $source_rpm =~ ^uboot-tools-[a-zA-Z0-9._-]+\.src\.rpm$ ]]
  bash os/dev/cache-github-assets.sh --boards "$source_rpm"
  sources=("$cache/$source_rpm" "$work/esp"/{COPYING.u-boot,LICENCE.broadcom})
fi

mkdir -p "$(dirname "$out")"
mkdir "$out"
cp "${sources[@]}" "$input"/{board,digest,revision} "$out/"
# Different installations of the same revision can have different disk bytes.
# Bind this export to the exact input the development channel will distribute.
disk=tilo-vm-$board.qcow2
disk_hash=$(sha256sum < "$input/disk/disk.qcow2" | cut -d' ' -f1)
printf '%s  %s\n' "$disk_hash" "$disk" > "$out/$disk.sha256"
hash=$(bash apps/imager/packaging/compress-raw.sh "$work/$raw" "$out/$raw.zst" -T4 -6)
printf '%s  %s\n' "$hash" "$raw" > "$out/$raw.sha256"
(cd "$out" && export LC_ALL=C && sha256sum -- * > SHA256SUMS)
