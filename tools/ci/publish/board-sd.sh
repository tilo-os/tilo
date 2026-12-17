#!/usr/bin/env bash
# A whole development system for a spare SD card. Never emit a live
# installer catalogue entry or a release receipt for these bytes.
set -euo pipefail
board=${1:?usage: board-sd.sh BOARD BOARD_OUTPUT OUT}
input=${2:?}
out=${3:?}
[[ $board == raspberry-pi-* && $board =~ ^[a-z0-9-]+$ && $(<"$input/board") == "$board" ]] ||
  { echo "wrong board disk for $board" >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/esp"
raw="tilo-dev-$board.img"
qemu-img convert -f qcow2 -O raw "$input/disk/disk.qcow2" "$work/$raw"
python3 -I os/dev/raspberry-pi-boot.py "$board" "$work/esp" --verify-disk "$work/$raw"

# Get the exact source name from the pinned binary package. The asset
# manifest authenticates both downloads before either enters this build.
cache=${TILO_GITHUB_ASSET_CACHE:-os/external-assets/cache}/boards
binary=("$cache"/uboot-images-armv8-*.noarch.rpm)
[[ ${#binary[@]} == 1 ]]
bash os/dev/cache-github-assets.sh --boards "${binary[0]##*/}"
source_rpm=$(rpm -qp --qf '%{SOURCERPM}' "${binary[0]}")
[[ $source_rpm =~ ^uboot-tools-[a-zA-Z0-9._-]+\.src\.rpm$ ]]
bash os/dev/cache-github-assets.sh --boards "$source_rpm"

mkdir -p "$(dirname "$out")"
mkdir "$out"
cp "$cache/$source_rpm" "$input"/{board,digest,revision} "$out/"
cp "$work/esp"/{COPYING.u-boot,LICENCE.broadcom} "$out/"
hash=$(bash apps/imager/packaging/compress-raw.sh "$work/$raw" "$out/$raw.zst" -T4 -6)
printf '%s  %s\n' "$hash" "$raw" > "$out/$raw.sha256"
(cd "$out" && sha256sum -- * > SHA256SUMS)
