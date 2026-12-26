#!/bin/bash
# Build the Rockchip U-Boot images that the mask ROM loads from the SD card.
#
# idbloader.img is the Rockchip TPL plus SPL. u-boot.itb is U-Boot proper.
# The TPL is Rockchip's DDR init blob, fetched and hash-checked here and never
# committed. BL31 is upstream Trusted Firmware-A. U-Boot is mainline.
set -euo pipefail

out="${1:?usage: build-orangepi-uboot.sh OUTPUT_DIR BOARD}"
board="${2:?missing Rockchip board}"
config=$(python3 -I "$(dirname "$0")/sd-boot.py" --rockchip-config "$board")
uboot_url=https://github.com/u-boot/u-boot/archive/refs/tags/v2026.07.tar.gz
uboot_sha256=21463d6d4498768d01fa192f6027468c04480d0daa99cd546f9a75a4d9ec353c
tfa_url=https://github.com/ARM-software/arm-trusted-firmware/archive/refs/tags/v2.14.0.tar.gz
tfa_sha256=d44936677a63c5216ffc151ae7711d458c992ef159a9df271fd9429f0a1cb5e5
rkbin=https://raw.githubusercontent.com/rockchip-linux/rkbin/3e288fe814e059dd06833495f845cab04ac20a5c
license_sha256=1b3cfbd212ef0e645b34aa6beee07343ce954a4f512338f12317ab297a9c9829
case "$config" in
  *-rk3566)
    plat=rk3568
    ddr=rk3566_ddr_1056MHz_v1.26.bin
    ddr_sha256=9966c21aadf00737ccecc2fad6fe3c902ff26956433029f70dfd759d4f60616a ;;
  *-rk3588|*-rk3588s)
    plat=rk3588
    ddr=rk3588_ddr_lp4_2112MHz_lp5_2400MHz_v1.24.bin
    ddr_sha256=2853a0da7ab895af43d50615af73eccf0694115dd0202483ee1c93c9071a42c3 ;;
  *) echo "no Rockchip loader for $board" >&2; exit 1 ;;
esac

# Check the actual FIT, including on cache hits, before installing it on a disk.
check_fit() {
  local fit=$1 selected compatible expected_board
  case "$board" in
    orangepi-5*) expected_board=xunlong,$board ;;
    quartz64-a|quartz64-b) expected_board=pine64,$board ;;
    soquartz-cm4) expected_board=pine64,soquartz-cm4io ;;
    radxa-cm3-io) expected_board=radxa,cm3-io ;;
    rock-3c|rock-5a|rock-5c|rock-5-itx) expected_board=radxa,$board ;;
    nanopi-r6c|nanopi-r6s) expected_board=friendlyarm,$board ;;
    odroid-m1s|odroid-m2) expected_board=hardkernel,$board ;;
    armsom-sige7) expected_board=armsom,sige7 ;;
    cm3588-nas) expected_board=friendlyarm,cm3588-nas ;;
    coolpi-4b) expected_board=coolpi,pi-4b ;;
    indiedroid-nova) expected_board=indiedroid,nova ;;
    radxa-zero-3e|radxa-zero-3w|nanopc-t6|nanopc-t6-lts|rock-5b|rock-5b-plus|rock-5t)
      # SPL selects a configuration from the shared FIT by hardware ID.
      local node models expected_models
      case "$board" in
        radxa-zero-*) expected_models=$'radxa,zero-3e\nradxa,zero-3w' ;;
        nanopc-*) expected_models=$'friendlyarm,nanopc-t6\nfriendlyarm,nanopc-t6-lts' ;;
        rock-*) expected_models=$'radxa,rock-5b\nradxa,rock-5b-plus\nradxa,rock-5t' ;;
      esac
      models=$(
        fdtget -l "$fit" /configurations | while read -r node; do
          compatible=$(fdtget -t s "$fit" "/configurations/$node" compatible) || exit 1
          printf '%s\n' "${compatible%% *}"
        done | LC_ALL=C sort
      )
      if [[ $models != "$expected_models" ]]; then
        printf 'Expected %s in %s, found %s\n' "$expected_models" "$fit" "$models" >&2
        return 1
      fi
      # If identification fails, the Rock 5B is U-Boot’s fallback.
      [[ $board == rock-* ]] || return 0
      expected_board=radxa,rock-5b ;;
    orangepi-3b-v*) return 0 ;; # Both 3B revisions share a loader.
    *) echo "No FIT identity for $board" >&2; return 1 ;;
  esac
  selected=$(fdtget -t s "$fit" /configurations default)
  compatible=$(fdtget -t s "$fit" "/configurations/$selected" compatible)
  if [[ ${compatible%% *} != "$expected_board" ]]; then
    printf 'Expected %s in %s, found %s\n' "$expected_board" "$fit" "$compatible" >&2
    return 1
  fi
}

mkdir -p "$out"
out="$(cd "$out" && pwd)"
stamp="$out/pins.sha256"
expected="$(printf 'config %s\nu-boot %s\ntfa %s\nddr %s\nlicense %s\n' \
  "$config" "$uboot_sha256" "$tfa_sha256" "$ddr_sha256" "$license_sha256")"
overlay=
if [[ $board == orangepi-5b || $board == odroid-m1s ]]; then
  overlay="$(dirname "$0")/$board-uboot.sh"
  read -r digest _ < <(sha256sum "$overlay")
  expected+=$'\n'"overlay $digest"
fi
if [ -s "$out/LICENSE.rkbin" ] && [ -s "$out/idbloader.img" ] && [ -s "$out/u-boot.itb" ] && [ -f "$stamp" ] \
    && [ "$(cat "$stamp")" = "$expected" ]; then
  check_fit "$out/u-boot.itb"
  printf 'Rockchip U-Boot already matches the pinned sources in %s\n' "$out"
  exit 0
fi

if [ "$(uname -m)" = aarch64 ]; then
  # Trusted Firmware-A treats an empty prefix as aarch64-none-elf-. That
  # tool's diagnostic is multi-line and breaks a makefile conditional, so the
  # native build names the host compiler. U-Boot parses a non-empty prefix as
  # a cross tuple and then fails to see that the host is aarch64, so it keeps
  # an empty prefix and uses the host gcc directly.
  tfa_cross=/usr/bin/
  uboot_cross=
  cc=gcc
else
  tfa_cross=aarch64-linux-gnu-
  uboot_cross=aarch64-linux-gnu-
  cc=aarch64-linux-gnu-gcc
fi
missing=""
for tool in "$cc" make dtc fdtget bison flex swig python3 bc; do
  command -v "$tool" >/dev/null || missing="$missing $tool"
done
python3 -c 'import elftools' >/dev/null 2>&1 || missing="$missing python3-pyelftools"
python3 -c 'import setuptools' >/dev/null 2>&1 || missing="$missing python3-setuptools"
# U-Boot's pylibfdt is a Python extension; it needs the interpreter's headers.
python3 -c 'import os, sysconfig; raise SystemExit(not os.path.exists(os.path.join(sysconfig.get_paths()["include"], "Python.h")))' \
  || missing="$missing python3-devel"
[ -f /usr/include/openssl/engine.h ] || missing="$missing openssl-devel-engine"
[ -f /usr/include/gnutls/gnutls.h ] || missing="$missing gnutls-devel"
if [ -n "$missing" ]; then
  printf 'Rockchip U-Boot build needs:%s\n' "$missing" >&2
  exit 1
fi

src="${TILO_ORANGEPI_UBOOT_CACHE:-$out/src}"
mkdir -p "$src"
fetch() {
  local url="$1" dest="$2" digest="$3"
  if [ ! -s "$dest" ] || ! printf '%s  %s\n' "$digest" "$dest" | sha256sum --check --status; then
    curl -fL --retry 3 -o "$dest.partial" "$url"
    mv "$dest.partial" "$dest"
    printf '%s  %s\n' "$digest" "$dest" | sha256sum --check --status
  fi
}
fetch "$uboot_url" "$src/u-boot-v2026.07.tar.gz" "$uboot_sha256"
fetch "$tfa_url" "$src/arm-trusted-firmware-v2.14.0.tar.gz" "$tfa_sha256"
fetch "$rkbin/bin/rk35/$ddr" "$src/$ddr" "$ddr_sha256"
fetch "$rkbin/LICENSE" "$out/LICENSE.rkbin" "$license_sha256"

rm -f "$stamp"
work="$out/build"
rm -rf "$work"
mkdir -p "$work"
tar -xzf "$src/u-boot-v2026.07.tar.gz" -C "$work"
tar -xzf "$src/arm-trusted-firmware-v2.14.0.tar.gz" -C "$work"
# Small assembler guests expose 16 CPUs even below 1 GiB. Budget 192 MiB
# per job. With 926 MiB usable, seven jobs exhausted memory building
# pylibfdt alongside the host tools. Four fit the smaller guest budget.
# shellcheck source=_common.sh
source "$(dirname "$0")/_common.sh"
jobs="$(cargo_build_jobs 0.1875)"
printf 'Building Rockchip firmware with %s parallel jobs\n' "$jobs"
make -C "$work/arm-trusted-firmware-2.14.0" CROSS_COMPILE="$tfa_cross" PLAT="$plat" -j"$jobs" bl31
export BL31="$work/arm-trusted-firmware-2.14.0/build/$plat/release/bl31/bl31.elf"
export ROCKCHIP_TPL="$src/$ddr"
uboot="$work/u-boot-2026.07"
if [[ -n $overlay ]]; then
  bash "$overlay" "$uboot"
fi
make -C "$uboot" CROSS_COMPILE="$uboot_cross" "${config}_defconfig"
make -C "$uboot" CROSS_COMPILE="$uboot_cross" -j"$jobs"
if [[ -n $overlay ]]; then
  if [[ $board == odroid-m1s ]]; then
    grep -Fxq 'CONFIG_ENV_IS_NOWHERE=y' "$uboot/.config"
    if grep -Fxq 'CONFIG_ENV_IS_IN_MMC=y' "$uboot/.config"; then
      echo "M1S loader uses persistent MMC environment" >&2
      exit 1
    fi
  fi
  grep -Fxq 'CONFIG_CMD_BOOTFLOW_FULL=y' "$uboot/.config"
  grep -Fxq 'CONFIG_BOOTCOMMAND="bootflow scan -bG mmc1"' "$uboot/.config"
  sd=$(fdtget "$uboot/u-boot.dtb" /aliases mmc1)
  [[ $sd == "$(fdtget "$uboot/u-boot.dtb" /chosen u-boot,spl-boot-order)" ]]
  [[ $(fdtget "$uboot/u-boot.dtb" "$sd" compatible) == *dw-mshc* ]]
fi
install -m 0644 "$work/u-boot-2026.07/idbloader.img" "$out/idbloader.img"
install -m 0644 "$work/u-boot-2026.07/u-boot.itb" "$out/u-boot.itb"
check_fit "$out/u-boot.itb"
printf '%s\n' "$expected" > "$stamp"
printf 'Rockchip U-Boot written to %s\n' "$out"
