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
# The base M4 reference trees from Asahi 7.3.10-1 use
# the same PHY and SPMI power controller as the M3 MacBook Air.
m4_digest=40589677c21e4779e45a18f454e04d31b4e5f7b07e829af7837337372c0d3dad
git -C "$work" diff --full-index --no-renames --no-color --diff-algorithm=myers \
    "$base" "$m4" -- 'arch/arm64/boot/dts/apple/t8132*' > "$work/m4-trees.patch"
printf '%s  %s\n' "$m4_digest" "$work/m4-trees.patch" | sha256sum -c -
# The two Mac Studios use a separate PCIe xHCI controller. Update the
# M3 Ultra board over the previous patch and add only the M4 Max desktop.
studio_digest=008b63da380df68374bad1a68020bd046ae916261bc691d67f3ecf1f513af866
git -C "$work" diff --full-index --no-renames --no-color --diff-algorithm=myers \
    "$asahi" "$m4" -- arch/arm64/boot/dts/apple/{t6032-j575d.dts,t6041-j575c.dts,t6041.dtsi,t6041-pmgr.dtsi,t604x-j575-j773.dtsi} > "$work/studio.patch"
printf '%s  %s\n' "$studio_digest" "$work/studio.patch" | sha256sum -c -
cat "$work/studio.patch" >> "$work/m4-trees.patch"
cat >> "$work/m4-trees.patch" <<'PATCH'
--- a/arch/arm64/boot/dts/apple/Makefile
+++ b/arch/arm64/boot/dts/apple/Makefile
@@ -94,6 +94,7 @@
 dtb-$(CONFIG_ARCH_APPLE) += t6032-j575d.dtb
 dtb-$(CONFIG_ARCH_APPLE) += t6034-j514m.dtb
 dtb-$(CONFIG_ARCH_APPLE) += t6034-j516m.dtb
+dtb-$(CONFIG_ARCH_APPLE) += t6041-j575c.dtb
 dtb-$(CONFIG_ARCH_APPLE) += t8112-j413.dtb
 dtb-$(CONFIG_ARCH_APPLE) += t8112-j415.dtb
 dtb-$(CONFIG_ARCH_APPLE) += t8112-j473.dtb
PATCH
mkdir -p "$out"
cp "$work/asahi.patch" "$work/m3-usb.patch" "$work/m4-trees.patch" "$out/"
cp "$(dirname "$0")/integration.patch" "$out/"

# Opt-in fast feedback before a full 16 KiB kernel build. Apply the same
# patches, in build-support.sh order, and run the RPM's tree checks.
if [[ ${2:-} == --check-trees ]]; then
    trees=arch/arm64/boot/dts/apple
    root=$work/source
    mkdir -p "$root/$trees"
    # Read only the Apple subtree. Restoring the full bindings directory
    # would fetch thousands of headers for unrelated platforms.
    git -C "$work" --work-tree="$root/$trees" restore --source="$base:$trees" --worktree -- .
    for patch in m3-usb m4-trees; do
        git -C "$root" apply --include="$trees/*" "$work/$patch.patch"
    done
    # Preserve the input bindings' symlink to the UAPI header.
    mkdir -p "$root/include"
    git -C "$work" --work-tree="$root/include" restore --source="$base:include" --worktree -- \
        dt-bindings/{gpio/gpio,input/input,input/linux-event-codes,leds/common}.h \
        dt-bindings/{interrupt-controller/{apple-aic,irq},phy/phy,pinctrl/apple,spmi/spmi}.h \
        uapi/linux/input-event-codes.h
    while read -r tree; do
        name=${tree%.dtb}
        cpp -nostdinc -I "$root/include" -undef -D__DTS__ -x assembler-with-cpp \
            "$root/$trees/$name.dts" | dtc -q -I dts -O dtb -o "$work/$tree" -
    done < <(awk '/^dtb-.* t[68][0-9]+-j.*[.]dtb$/ {print $NF}' "$root/$trees/Makefile")
    python3 -B "$(dirname "$0")/../tests/apple-usb.py" "$work"
fi
