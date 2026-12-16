#!/usr/bin/env bash
# Exercise the SD firmware sets against an ARM64 EFI application.
# No mounts, sudo or block devices. The shared asset cache can be read-only.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
helper="$repo/os/dev/raspberry-pi-boot.py"
loader="${1:?supply an ARM64 EFI application}"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for board in raspberry-pi-4b raspberry-pi-400 raspberry-pi-cm4-io raspberry-pi-5; do
  dir="$work/$board"
  stage="$dir/stage"
  esp="$dir/esp"
  boot="$esp/EFI/BOOT/BOOTAA64.EFI"
  mkdir -p "$stage" "$esp/EFI/BOOT" "$dir/readback"
  profile() {
    printf '{"schema_version":1,"id":"%s","architecture":"%s"}\n' "$1" "$2" |
      python3 -I "$helper" "$board" "$stage" --check-profile
  }
  other=raspberry-pi-4b
  if [ "$board" = "$other" ]; then other=raspberry-pi-400; fi
  if profile "$other" aarch64 2>"$dir/log" || profile "$board" x86_64 2>>"$dir/log"; then
    echo "accepted firmware for a different model or architecture" >&2
    exit 1
  fi
  test "$(grep -Fc "the image is not built for $board" "$dir/log")" = 2
  test ! -e "$stage/u-boot.bin"
  profile "$board" aarch64
  install=(python3 -I "$helper" "$board" "$stage" --install "$esp")
  refuse() {
    if "${install[@]}" >"$dir/log" 2>&1; then
      echo "unexpected success for $board with $1" >&2
      exit 1
    fi
    grep -Fq "$1" "$dir/log" || { cat "$dir/log" >&2; exit 1; }
    test ! -e "$esp/config.txt" && test ! -e "$esp/u-boot.bin"
  }
  refuse "lacks the ARM64 fallback loader"
  python3 - "$loader" "$boot" <<'PY'
from pathlib import Path
import struct, sys
data = bytearray(Path(sys.argv[1]).read_bytes())
struct.pack_into("<H", data, struct.unpack_from("<I", data, 60)[0] + 4, 0x8664)
Path(sys.argv[2]).write_bytes(data)
PY
  refuse "loader PE machine"
  cp "$loader" "$boot"
  touch "$esp/CONFIG.TXT"
  refuse "refusing to replace"
  rm "$esp/CONFIG.TXT"
  cp "$stage/u-boot.bin" "$dir/good"
  printf 'tampered' >> "$stage/u-boot.bin"
  refuse "checksum mismatch"
  mv "$dir/good" "$stage/u-boot.bin"
  # Same SoC and U-Boot, different device trees. Reject a renamed 4B tree.
  case "$board" in
    raspberry-pi-4b) dtb=bcm2711-rpi-4-b.dtb ;;
    raspberry-pi-400) dtb=bcm2711-rpi-400.dtb ;;
    raspberry-pi-cm4-io) dtb=bcm2711-rpi-cm4.dtb ;;
    raspberry-pi-5) dtb=bcm2712-rpi-5-b.dtb ;;
  esac
  if [[ $board == raspberry-pi-400 || $board == raspberry-pi-cm4-io ]]; then
    mv "$stage/$dtb" "$dir/original.dtb"
    cp "$work/raspberry-pi-4b/stage/bcm2711-rpi-4-b.dtb" "$stage/$dtb"
    refuse "checksum mismatch for $dtb"
    mv "$dir/original.dtb" "$stage/$dtb"
  fi
  "${install[@]}"
  truncate -s 96M "$dir/fat.img"
  mformat -F -i "$dir/fat.img" ::
  mcopy -s -i "$dir/fat.img" "$esp"/* ::/
  mcopy -s -i "$dir/fat.img" '::/*' "$dir/readback/"
  diff -r "$esp" "$dir/readback"
  cmp "$loader" "$boot"
  grep -Fxq 'kernel=u-boot.bin' "$esp/config.txt"
  if [ "$board" != raspberry-pi-5 ]; then
    trees=("$esp"/*.dtb)
    [[ ${#trees[@]} == 1 && ${trees[0]} == "$esp/$dtb" ]]
    test -s "$esp/$dtb"
    test -s "$esp/start4.elf"
    test -s "$esp/fixup4.dat"
  else
    test -s "$esp/$dtb"
    test -s "$esp/bcm2712-d-rpi-5-b.dtb"
    test ! -e "$esp/start4.elf"
  fi
  echo "ok    $board boot files survived FAT32 readback"
done
