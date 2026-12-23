#!/usr/bin/env bash
# Extract input and M3 USB support from Asahi Linux 7.2.15-2,
# relative to the stable kernel it is based on. Keep the Tilo kernel, its
# config and its other drivers. The network is outside the kernel build.
set -euo pipefail
out=${1:?expected output directory}
base=497791a0a96b866d90add64041c47acdff49cae6
asahi=6ba0637d1ed9a2e3639dd3fc9eca6cd0483a6434
m4=bd1986180244329d2041ba4b4c46e7bed4fe2c06
digest=818ab5565e87bb0cd636418bf23cacc4f66aa91c6f71a20f376eb44469a7dfe1
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git init -q --bare "$work"
git -C "$work" remote add origin https://github.com/AsahiLinux/linux.git
git -C "$work" fetch -q --no-tags --depth=1 --filter=tree:0 origin "$base" "$asahi" "$m4"
# Keep our existing HID parser limits for unrelated devices (integration.patch).
git -C "$work" diff --full-index --no-renames --no-color --diff-algorithm=myers \
    "$base" "$asahi" -- include/linux/hid.h drivers/hid \
    drivers/soc/apple/{rtkit-helper,dockchannel}.c include/linux/soc/apple/dockchannel.h \
    ':!drivers/hid/hid-core.c' > "$work/asahi.patch"
printf '%s  %s\n' "$digest" "$work/asahi.patch" | sha256sum -c -
# Take the Apple DT Makefile with the trees it adds, including models
# without a disk profile. Paired Macs supply their own tree at boot.
usb_digest=01a68009dcaaeaa7ca3667fae6b0b7d691480c0f6d04d7fa622490fa694747f6
git -C "$work" diff --full-index --no-renames --no-color --diff-algorithm=myers \
    "$base" "$asahi" -- 'arch/arm64/boot/dts/apple/t8122*' \
    'arch/arm64/boot/dts/apple/t603*' \
    arch/arm64/boot/dts/apple/Makefile \
    arch/arm64/boot/dts/apple/hwmon-{common,fan,fan-dual,laptop}.dtsi \
    arch/arm64/boot/dts/apple/isp-{common,imx364,imx558-cfg0}.dtsi \
    drivers/phy/apple/atc.c drivers/soc/apple/tunable.c \
    drivers/spmi drivers/usb/typec/{mux.c,mux.h,tipd} include/linux/usb/typec_mux.h > "$work/m3-usb.patch"
printf '%s  %s\n' "$usb_digest" "$work/m3-usb.patch" | sha256sum -c -
# Only the base M4 reference trees come from Asahi 7.3.10-1. They use
# the same PHY and SPMI power controller as the M3 MacBook Air.
m4_digest=40589677c21e4779e45a18f454e04d31b4e5f7b07e829af7837337372c0d3dad
git -C "$work" diff --full-index --no-renames --no-color --diff-algorithm=myers \
    "$base" "$m4" -- 'arch/arm64/boot/dts/apple/t8132*' > "$work/m4-trees.patch"
printf '%s  %s\n' "$m4_digest" "$work/m4-trees.patch" | sha256sum -c -
mkdir -p "$out"
cp "$work/asahi.patch" "$work/m3-usb.patch" "$work/m4-trees.patch" "$out/"
cp "$(dirname "$0")/integration.patch" "$out/"
