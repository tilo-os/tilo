#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Apply to a clean U-Boot v2026.07 tree before make odroid-m1s-rk3566_defconfig.
set -euo pipefail
uboot=${1:?path to the extracted U-Boot tree}

# The M1S has soldered eMMC. Once the card's loader has control, neither
# read boot commands from persistent storage nor fall back to internal media.
config="$uboot/configs/odroid-m1s-rk3566_defconfig"
sed -i '/^CONFIG_ENV_IS_IN_MMC=/d; /^CONFIG_ENV_RELOC_GD_ENV_ADDR=/d' "$config"
cat >> "$config" <<'CONFIG'
CONFIG_ENV_IS_NOWHERE=y
CONFIG_USE_BOOTCOMMAND=y
CONFIG_BOOTCOMMAND="bootflow scan -bG mmc1"
CONFIG
cat >> "$uboot/arch/arm/dts/rk3566-odroid-m1s-u-boot.dtsi" <<'DTS'

/ {
    chosen {
        u-boot,spl-boot-order = &sdmmc0;
    };
};
DTS
