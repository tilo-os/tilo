#!/usr/bin/env bash
# The downstream Pi 500 DTS inherits the D0 Pi 5B, changing the model,
# power key debounce and GPIO line names. Keep the kernel's own bus and
# driver bindings. Only copy those properties from the pinned firmware DT.
# https://github.com/raspberrypi/linux/blob/ba32401d1a428be5a16e4900d03ec8334f8e5a42/arch/arm64/boot/dts/broadcom/bcm2712-rpi-500.dts
set -euo pipefail
base=${1:?expected the kernel D0 tree}
out=${2:?expected a new Pi 500 tree path}
asset=rpi-12eeaa1-bcm2712-rpi-500.dtb
dev=$(dirname "$0")
TILO_ASSET_OFFLINE=1 bash "$dev/cache-github-assets.sh" --boards "$asset"
firmware=${TILO_GITHUB_ASSET_CACHE:-$dev/../external-assets/cache}/boards/$asset
kernel_id=$(fdtget -t s "$base" / compatible)
firmware_id=$(fdtget -t s "$firmware" / compatible)
[[ $kernel_id == 'raspberrypi,5-model-b-d0 brcm,bcm2712-d0' ]] ||
    { echo "Pi 500 requires the packaged D0 kernel tree, got $kernel_id" >&2; exit 1; }
[[ $firmware_id == 'raspberrypi,500 brcm,bcm2712' ]] ||
    { echo "Expected Pi 500 firmware, got $firmware_id" >&2; exit 1; }

tree=$(mktemp)
trap 'rm -f "$tree"' EXIT
cp "$base" "$tree"
# Byte arrays preserve empty GPIO names, which still consume line numbers.
copy_property() {
    local bytes
    local -a values
    bytes=$(fdtget -t bx "$firmware" "$1" "$3")
    read -r -a values <<< "$bytes"
    fdtput -t bx "$tree" "$2" "$3" "${values[@]}"
}
# The firmware identifies the board, the kernel supplies the SoC binding.
fdtput -t s "$tree" / compatible raspberrypi,500 brcm,bcm2712-d0
copy_property / / model
# The two trees put RP1 on different buses. Match their labels, not paths.
copy_binding() {
    local source target
    source=$(fdtget -t s "$firmware" /__symbols__ "$1")
    target=$(fdtget -t s "$base" /__symbols__ "$2")
    copy_property "$source" "$target" "$3"
}
copy_binding pwr_key power_button debounce-interval
for gpio in gio gio_aon rp1_gpio; do
    copy_binding "$gpio" "$gpio" gpio-line-names
done
install -m 0644 "$tree" "$out"
