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
[[ $(fdtget -t s "$base" / compatible) == 'raspberrypi,5-model-b brcm,bcm2712' &&
   $(fdtget -t s "$base" /soc@107c000000/pinctrl@7d504100 compatible) == 'brcm,bcm2712d0-pinctrl' &&
   $(fdtget -t s "$firmware" / compatible) == 'raspberrypi,500 brcm,bcm2712' ]] ||
    { echo 'Pi 500 requires a D0 kernel tree and Pi 500 firmware' >&2; exit 1; }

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
copy_property / / compatible
copy_property / / model
copy_property /pwr_button/pwr /gpio-keys/power-button debounce-interval
copy_property /soc@107c000000/gpio@7d508500 /soc@107c000000/gpio@7d508500 gpio-line-names
copy_property /soc@107c000000/gpio@7d517c00 /soc@107c000000/gpio@7d517c00 gpio-line-names
copy_property /axi/pcie@1000120000/rp1/gpio@d0000 \
    /axi/pcie@1000120000/pci@0,0/dev@0,0/pci-ep-bus@1/pinctrl@400d0000 gpio-line-names
install -m 0644 "$tree" "$out"
