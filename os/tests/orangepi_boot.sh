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
  printf '%s %s\n' "${source/arm-trusted-firmware/tfa}" "$hash" >> "$work/sources"
done

export_disk() {
  qemu-img convert -f raw -O qcow2 "$raw" "$work/disk/disk.qcow2"
  bash tools/ci/publish/board-media.sh sd "$board" "$work" "$1" "$work"
}
printf 'licence\n' > "$loader/LICENSE.rkbin"
read -r hash _ < <(sha256sum "$loader/LICENSE.rkbin")
printf 'license %s\n' "$hash" >> "$work/sources"
stage_loader() {
  local config hash
  config=$(python3 -I os/dev/sd-boot.py --rockchip-config "$1")
  cp "$work/sources" "$loader/pins.sha256"
  if [[ $1 == orangepi-5b || $1 == odroid-m1s ]]; then
    read -r hash _ < <(sha256sum "os/dev/$1-uboot.sh")
    printf 'overlay %s\n' "$hash" >> "$loader/pins.sha256"
  fi
  printf 'config %s\n' "$config" >> "$loader/pins.sha256"
}

# Same SoC, different wiring. Reject a mismatched image before installation
# and a mismatched loader at export.
boards=(orangepi-5-plus orangepi-5 orangepi-5b orangepi-5-max orangepi-5-ultra nanopi-r6c nanopi-r6s nanopc-t6 nanopc-t6-lts odroid-m1s odroid-m2 armsom-sige7 quartz64-a quartz64-b soquartz-cm4 radxa-cm3-io rock-3c radxa-zero-3e radxa-zero-3w rock-5a rock-5b rock-5b-plus rock-5t rock-5c rock-5-itx cm3588-nas coolpi-4b indiedroid-nova orangepi-3b-v1-1 orangepi-3b-v2-1)
board=${boards[0]}
esp="$raw@@16777216"
python3 -I os/tests/board_boot_fixture.py "$work" "$esp" "${boards[@]}"
read -r _ uki < "$work/boot.conf"
printf '%s\n' "$board" > "$work/board"
stage_loader rock-5b
if python3 -I os/dev/sd-boot.py "$board" "$loader" --check-profile 2>"$work/log" \
    <<<'{"schema_version":1,"architecture":"aarch64","id":"rock-5b"}'; then
  echo "accepted a ROCK 5B image for Orange Pi 5 Plus" >&2
  exit 1
fi
grep -Fq "not built for $board" "$work/log"
if export_disk "$work/bad" 2>"$work/log"; then
  echo "accepted a ROCK 5B loader on Orange Pi 5 Plus" >&2
  exit 1
fi
grep -Fq 'wrong loader' "$work/log"

for board in "${boards[@]}"; do
  printf '%s\n' "$board" > "$work/board"
  mcopy -o -i "$esp" "$work/$board.efi" "::$uki"
  case "$board" in
    orangepi-5b) wrong=orangepi-5 ;;
    orangepi-5-ultra) wrong=orangepi-5-max ;;
    odroid-m1s) wrong=odroid-m2 ;;
    soquartz-cm4) wrong=radxa-cm3-io ;;
    radxa-cm3-io) wrong=soquartz-cm4 ;;
    quartz64-b) wrong=quartz64-a ;;
    *) wrong= ;;
  esac
  if [[ -n $wrong ]]; then
    stage_loader "$wrong"
    if export_disk "$work/bad" 2>"$work/log"; then
      echo "accepted a $wrong loader on $board" >&2
      exit 1
    fi
    grep -Fq 'wrong loader' "$work/log"
  fi
  # A correct loader cannot compensate for the wrong Linux tree.
  tree=rk3588-$board.dtb
  case "$board" in
    orangepi-5b) sibling=orangepi-5; tree=rk3588s-$board.dtb ;;
    odroid-m1s) sibling=odroid-m2; tree=rk3566-$board.dtb ;;
    soquartz-cm4) sibling=radxa-cm3-io; tree=rk3566-$board.dtb ;;
    radxa-cm3-io) sibling=soquartz-cm4; tree=rk3566-$board.dtb ;;
    quartz64-b) sibling=quartz64-a; tree=rk3566-$board.dtb ;;
    radxa-zero-3w) sibling=radxa-zero-3e; tree=rk3566-$board.dtb ;;
    nanopc-t6-lts) sibling=nanopc-t6 ;;
    rock-5b-plus|rock-5t) sibling=rock-5b ;;
    *) sibling= ;;
  esac
  if [[ -n $sibling ]]; then
    mcopy -o -i "$esp" "$work/$sibling.efi" "::$uki"
    stage_loader "$board"
    if export_disk "$work/wrong-$board" 2>"$work/log"; then
      echo "accepted a $sibling kernel tree on $board" >&2
      exit 1
    fi
    grep -Fq "$tree" "$work/log" || { cat "$work/log" >&2; exit 1; }
    mcopy -o -i "$esp" "$work/$board.efi" "::$uki"
  fi
  stage_loader "$board"
  out=$work/export-$board
  export_disk "$out"
  (cd "$out" && sha256sum -c SHA256SUMS)
  if [[ $board == orangepi-5b || $board == odroid-m1s ]]; then
    cmp "os/dev/$board-uboot.sh" "$out/$board-uboot.sh"
  fi
  zstd -dc "$out/tilo-dev-$board.img.zst" | cmp "$raw" -
  for source in "$loader"/*.tar.gz "$loader/LICENSE.rkbin"; do
    cmp "$source" "$out/${source##*/}"
  done
done

# The loader is shared, but the Linux device trees are revision-specific.
if bash tools/ci/publish/board-media.sh sd orangepi-3b-v1-1 "$work" "$work/bad" "$work" 2>"$work/log"; then
  echo "accepted v2.1 disk as v1.1" >&2
  exit 1
fi
grep -Fq 'wrong board disk' "$work/log"
test ! -e "$work/bad"

# Even with the sidecar changed, the shared loader cannot mask the wrong UKI.
printf '%s\n' orangepi-3b-v1-1 > "$work/board"
if bash tools/ci/publish/board-media.sh sd orangepi-3b-v1-1 "$work" "$work/bad" "$work" 2>"$work/log"; then
  echo "accepted a v2.1 kernel tree on a relabelled v1.1 disk" >&2
  exit 1
fi
grep -Fq 'rk3566-orangepi-3b-v1.1.dtb' "$work/log"
printf '%s\n' "$board" > "$work/board"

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
