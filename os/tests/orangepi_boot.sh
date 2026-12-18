#!/usr/bin/env bash
# Exercise the exported disk through its real GPT, FAT and QCOW2 boundaries.
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
raw=$work/disk.img
loader=$work/disk/rockchip
mkdir -p "$loader"
truncate -s 116M "$raw"
sfdisk "$raw" >/dev/null <<'GPT'
label: gpt
start=2048, size=30720, type=L, name=rockchip-loader
start=32768, size=196608, type=U
GPT
truncate -s 96M "$work/esp"
mformat -F -i "$work/esp" ::
mmd -i "$work/esp" ::/EFI ::/EFI/BOOT
mcopy -i "$work/esp" "${1:?supply an ARM64 EFI application}" ::/EFI/BOOT/BOOTAA64.EFI
dd if="$work/esp" of="$raw" bs=1M seek=16 conv=notrunc,sparse status=none
printf 'first loader' > "$loader/idbloader.img"
printf 'second loader' > "$loader/u-boot.itb"
python3 -I os/dev/install-rockchip-loader.py "$raw" "$loader/idbloader.img" "$loader/u-boot.itb"
printf 'test revision\n' > "$work/revision"
printf 'test digest\n' > "$work/digest"
for source in u-boot arm-trusted-firmware; do
  file=$loader/$source-test.tar.gz
  printf '%s\n' "$source" > "$file"
  read -r hash _ < <(sha256sum "$file")
  printf '%s %s\n' "${source/arm-trusted-firmware/tfa}" "$hash" >> "$loader/pins.sha256"
done

export_disk() {
  qemu-img convert -f raw -O qcow2 "$raw" "$work/disk/disk.qcow2"
  bash tools/ci/publish/board-sd.sh "$board" "$work" "$1"
}
for board in orangepi-3b-v1-1 orangepi-3b-v2-1; do
  printf '%s\n' "$board" > "$work/board"
  out=$work/export-$board
  export_disk "$out"
  (cd "$out" && sha256sum -c SHA256SUMS)
  zstd -dc "$out/tilo-dev-$board.img.zst" | cmp "$raw" -
  for source in "$loader"/*.tar.gz; do
    cmp "$source" "$out/${source##*/}"
  done
done

# The loader is shared, but the Linux device trees are revision-specific.
if bash tools/ci/publish/board-sd.sh orangepi-3b-v1-1 "$work" "$work/bad" 2>"$work/log"; then
  echo "accepted v2.1 disk as v1.1" >&2
  exit 1
fi
grep -Fq 'wrong board disk' "$work/log"
test ! -e "$work/bad"

# Corrupt each stage independently and ensure export never repairs a bad disk.
for lba in 64 16384; do
  printf X | dd of="$raw" bs=1 seek=$((lba * 512)) conv=notrunc status=none
  if export_disk "$work/bad" 2>"$work/log"; then
    echo "accepted damaged loader at LBA $lba" >&2
    exit 1
  fi
  grep -Fq "mismatch at LBA $lba" "$work/log" || { cat "$work/log" >&2; exit 1; }
  test ! -e "$work/bad"
  python3 -I os/dev/install-rockchip-loader.py "$raw" "$loader/idbloader.img" "$loader/u-boot.itb"
done

printf 'wrong source' > "$loader/u-boot-test.tar.gz"
if export_disk "$work/bad" 2>"$work/log"; then
  echo "accepted the wrong U-Boot source" >&2
  exit 1
fi
grep -Fq 'wrong source for u-boot' "$work/log" || { cat "$work/log" >&2; exit 1; }
