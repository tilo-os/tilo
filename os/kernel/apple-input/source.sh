#!/usr/bin/env bash
# Extract only the keyboard and trackpad drivers from Asahi Linux 7.2.15-2,
# relative to the stable kernel it is based on. Keep the Tilo kernel, its
# config and its other drivers. The network is outside the kernel build.
set -euo pipefail
out=${1:?expected output directory}
base=497791a0a96b866d90add64041c47acdff49cae6
asahi=6ba0637d1ed9a2e3639dd3fc9eca6cd0483a6434
digest=818ab5565e87bb0cd636418bf23cacc4f66aa91c6f71a20f376eb44469a7dfe1
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git init -q --bare "$work"
git -C "$work" remote add origin https://github.com/AsahiLinux/linux.git
git -C "$work" fetch -q --no-tags --depth=1 --filter=tree:0 origin "$base" "$asahi"
# Keep our existing HID parser limits for unrelated devices (integration.patch).
git -C "$work" diff --full-index --no-renames --no-color --diff-algorithm=myers \
    "$base" "$asahi" -- include/linux/hid.h drivers/hid \
    drivers/soc/apple/{rtkit-helper,dockchannel}.c include/linux/soc/apple/dockchannel.h \
    ':!drivers/hid/hid-core.c' > "$work/asahi.patch"
printf '%s  %s\n' "$digest" "$work/asahi.patch" | sha256sum -c -
mkdir -p "$out"
cp "$work/asahi.patch" "$out/"
cp "$(dirname "$0")/integration.patch" "$out/"
