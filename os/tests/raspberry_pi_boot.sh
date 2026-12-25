#!/usr/bin/env bash
# Exercise the SD firmware sets against an ARM64 EFI application.
# No mounts, sudo or block devices. The shared asset cache can be read-only.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
helper="$repo/os/dev/sd-boot.py"
loader="${1:?supply an ARM64 EFI application}"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for board in raspberry-pi-4b raspberry-pi-400 raspberry-pi-cm4-io raspberry-pi-5 raspberry-pi-5-d0 raspberry-pi-500; do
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
  if [ "$board" = raspberry-pi-5-d0 ]; then other=raspberry-pi-5; fi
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
  # Firmware picks a tree by filename. Check both a stale file on the ESP
  # and a different tree renamed to the right filename in the staging area.
  case "$board" in
    raspberry-pi-4b) dtb=bcm2711-rpi-4-b.dtb ;;
    raspberry-pi-400) dtb=bcm2711-rpi-400.dtb ;;
    raspberry-pi-cm4-io) dtb=bcm2711-rpi-cm4.dtb ;;
    raspberry-pi-5) dtb=bcm2712-rpi-5-b.dtb ;;
    raspberry-pi-500) dtb=bcm2712-rpi-500.dtb; other=raspberry-pi-5-d0 ;;
    raspberry-pi-5-d0) dtb=bcm2712-d-rpi-5-b.dtb ;;
  esac
  if [ "$board" != raspberry-pi-4b ]; then
    wrong=("$work/$other/stage"/*.dtb)
    stale="$esp/$(basename "${wrong[0]}" | tr '[:lower:]' '[:upper:]')"
    cp "${wrong[0]}" "$stale"
    refuse "different board's device tree"
    rm "$stale"
    mv "$stage/$dtb" "$dir/original.dtb"
    cp "${wrong[0]}" "$stage/$dtb"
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
  trees=("$esp"/*.dtb)
  [[ ${#trees[@]} == 1 && ${trees[0]} == "$esp/$dtb" ]]
  test -s "$esp/$dtb"
  if [[ $dtb == bcm2711-* ]]; then
    test -s "$esp/start4.elf"
    test -s "$esp/fixup4.dat"
  else
    test ! -e "$esp/start4.elf"
    test ! -e "$esp/fixup4.dat"
  fi
  # Exercise the same conversion and readback as the real SD export,
  # including a nonzero GPT offset. No host block device is involved.
  disk="$dir/disk.img"
  truncate -s 100M "$disk"
  printf 'label: gpt\nstart=2048, size=196608, type=U\n' | sfdisk "$disk" >/dev/null
  python3 -I "$repo/os/tests/board_boot_fixture.py" "$dir" "$dir/fat.img" "$board" "$other"
  dd if="$dir/fat.img" of="$disk" bs=1M seek=1 conv=notrunc,sparse status=none
  mkdir "$dir/disk"
  qemu-img convert -f raw -O qcow2 "$disk" "$dir/disk/disk.qcow2"
  printf '%s\n' "$board" > "$dir/board"
  printf 'test revision\n' > "$dir/revision"
  printf 'test digest\n' > "$dir/digest"
  (cd "$repo" && bash tools/ci/publish/board-media.sh sd "$board" "$dir" "$dir/export" "$dir")
  (cd "$dir/export" && sha256sum -c SHA256SUMS && test -s uboot-tools-*.src.rpm)
  zstd -dc "$dir/export/tilo-dev-$board.img.zst" | cmp "$disk" -
  mkdir "$dir/bad"
  if python3 -I "$helper" "$other" "$dir/bad" --verify-disk "$disk" "$dir" 2>"$dir/log"; then
    echo "accepted a $board disk as $other" >&2
    exit 1
  fi
  grep -Fq 'unexpected device trees' "$dir/log"
  # Keep the firmware intact but give Linux a different Pi 5 family tree.
  if [[ $board == raspberry-pi-5-d0 || $board == raspberry-pi-500 ]]; then
    mkdir "$dir/swapped"
    read -r _ uki < "$dir/boot.conf"
    mcopy -o -i "$disk@@1048576" "$dir/$other.efi" "::$uki"
    if python3 -I "$helper" "$board" "$dir/swapped" --verify-disk "$disk" "$dir" 2>"$dir/log"; then
      echo "accepted a $other kernel image on a $board disk" >&2
      exit 1
    fi
    grep -Fq "$dtb" "$dir/log"
    mcopy -o -i "$disk@@1048576" "$dir/$board.efi" "::$uki"
  fi
  mkdir "$dir/damaged"
  printf 'broken' > "$dir/broken"
  mcopy -o -i "$disk@@1048576" "$dir/broken" ::/u-boot.bin
  if python3 -I "$helper" "$board" "$dir/damaged" --verify-disk "$disk" "$dir" 2>"$dir/log"; then
    echo "accepted a corrupt bootloader on $board" >&2
    exit 1
  fi
  grep -Fq 'checksum mismatch for u-boot.bin' "$dir/log"
  echo "ok    $board boot files survived FAT32 readback"
done
