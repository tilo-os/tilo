#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Apply to a clean U-Boot v2026.07 tree before make orangepi-5b-rk3588s_defconfig.
set -euo pipefail
uboot=${1:?path to the extracted U-Boot tree}

# Upstream supplies a 5B tree but only a 5 defconfig. The 5B has eMMC
# instead of the 5's SPI flash. Load both stages from microSD (mmc1).
{
  sed -e 's/rk3588s-orangepi-5/rk3588s-orangepi-5b/g' \
      -e '/^CONFIG_.*SPI/d' -e '/^CONFIG_SF_/d' -e '/^CONFIG_ROCKCHIP_SFC=/d' \
      "$uboot/configs/orangepi-5-rk3588s_defconfig"
  echo 'CONFIG_USE_BOOTCOMMAND=y'
  echo 'CONFIG_BOOTCOMMAND="bootflow scan -bG mmc1"'
} > "$uboot/configs/orangepi-5b-rk3588s_defconfig"
cat > "$uboot/arch/arm/dts/rk3588s-orangepi-5b-u-boot.dtsi" <<'DTS'
#include "rk3588s-u-boot.dtsi"

/ {
    chosen {
        u-boot,spl-boot-order = &sdmmc;
    };
};
DTS
