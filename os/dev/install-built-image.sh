# shellcheck shell=bash
# Sourced by build-image.sh after the container is ready. The image may be
# freshly built or supplied by a caller using TILO_SKIP_BUILD.
msg "2/2 installing $TILO_IMAGE to disk"
# shellcheck disable=SC1091
. "$TILO_OS_DIR/account.env"
rm -rf "$TILO_OUTPUT/qcow2" "$TILO_OUTPUT"/manifest* 2>/dev/null || true
OUTDIR="$(dirname "$TILO_DISK")"
INSTALL_LOG="$OUTDIR/.install.log"
disk_args=(--user "$TILO_ACCOUNT")
if [ -n "${TILO_DISK_ROOTFS:-}" ]; then
  case "$TILO_DISK_ROOTFS" in
    btrfs|ext4) disk_args+=(--rootfs "$TILO_DISK_ROOTFS") ;;
    *) die "TILO_DISK_ROOTFS must be btrfs or ext4" ;;
  esac
fi
if [ -n "${TILO_DEV_DIRECT_BUNDLE_DIR:-}" ]; then
  disk_args+=(--direct-boot-bundle "$TILO_DEV_DIRECT_BUNDLE_DIR")
fi
if [ -n "${TILO_TARGET_IMGREF:-}" ]; then
  disk_args+=(--target-imgref "$TILO_TARGET_IMGREF")
fi
# Make the installed root a LUKS2 volume (disk-image.sh --encrypt), unlocked at
# boot by the factors tilo-disk-encrypt enrols. Its recovery key is written to
# $OUTDIR/recovery-key.txt; a headless server's boot asks for it unless the
# image carries a signed boot chain for the TPM keyslot.
if [ "${TILO_ENCRYPT_INSTALL:-0}" = 1 ]; then
  disk_args+=(--encrypt)
fi
# A seed disk to start from (disk-image.sh --seed-raw): a build host that writes disk after
# disk keeps the composefs objects the images share instead of installing every one again.
if [ -n "${TILO_DISK_SEED_RAW:-}" ]; then
  disk_args+=(--seed-raw "$TILO_DISK_SEED_RAW")
fi
# A build host that copies the disk somewhere else before it is booted takes the raw disk and skips the qcow2 conversion here (disk-image.sh
# --raw): $OUTDIR/disk.raw instead of TILO_DISK.
if [ "${TILO_DISK_RAW:-0}" = 1 ]; then
  disk_args+=(--raw)
  TILO_DISK="$OUTDIR/disk.raw"
fi
# Release check only: the /etc half of os/dev/validation-access.sh, written into
# this disk copy; `vm.sh boot` attaches the signed extension it trusts
# (TILO_VM_VALIDATION_SYSEXT).
if [ -n "${TILO_VALIDATION_ETC:-}" ]; then
  disk_args+=(--etc-overlay "$TILO_VALIDATION_ETC")
fi
# Whole-disk virtual size (disk-image.sh --size). The qcow2 stays sparse, so a
# dev VM disk with room for builds and account layers costs nothing until written.
if [ -n "${TILO_DISK_SIZE:-}" ]; then
  disk_args+=(--size "$TILO_DISK_SIZE")
fi
# An existing board image already has its hardware profile and sealed UKI.
# Only select the SD firmware here. The writer checks it against that image.
if [ -n "${TILO_DISK_RASPBERRY_PI:-}" ]; then
  [ "$TILO_SKIP_BUILD" = 1 ] || die "TILO_DISK_RASPBERRY_PI requires an existing image"
  disk_args+=(--raspberry-pi "$TILO_DISK_RASPBERRY_PI")
else
  case "$TILO_HARDWARE_PROFILE" in
    raspberry-pi-*) disk_args+=(--raspberry-pi "$TILO_HARDWARE_PROFILE") ;;
  esac
fi
# Rockchip boards: the mask ROM loads U-Boot from fixed LBAs in front of the
# ESP. TILO_ROCKCHIP_LOADER names the loader directory for an image built
# elsewhere (TILO_SKIP_BUILD); the loader is rebuilt only when its pinned
# sources change.
rockchip_board=${TILO_DISK_ROCKCHIP:-$TILO_HARDWARE_PROFILE}
rockchip_config=
if [ "$rockchip_board" != generic ]; then
  rockchip_config=$(python3 -I "$TILO_OS_DIR/dev/sd-boot.py" --rockchip-config "$rockchip_board")
fi
if [ -n "$rockchip_config" ]; then
  loader="${TILO_ROCKCHIP_LOADER:-$TILO_OUTPUT/$rockchip_board-loader}"
  podman run --rm --network none --entrypoint /usr/bin/cat "$TILO_IMAGE" /usr/lib/tilo/hardware-profile.json |
    python3 -I "$TILO_OS_DIR/dev/sd-boot.py" "$rockchip_board" "$loader" --check-profile
  "$TILO_OS_DIR/dev/build-orangepi-uboot.sh" "$loader" "$rockchip_board"
  disk_args+=(--boot-gap 16M --rockchip-loader "$loader")
elif [ -n "${TILO_DISK_ROCKCHIP:-}${TILO_ROCKCHIP_LOADER:-}" ]; then
  die "no Rockchip loader for $rockchip_board"
fi

# One install pass of exactly this image: its UKI is sealed first with the composefs digest
# `bootc install` computes for it (os/dev/_common.sh seal_image_for_install).
if [[ -n ${TILO_EXPECT_SEALED_DIGEST:-} && $TILO_SKIP_BUILD != 1 ]]; then
  die "TILO_EXPECT_SEALED_DIGEST requires an existing image"
fi
seal_image_for_install "$TILO_IMAGE" "${TILO_EXPECT_SEALED_DIGEST:-}"
"$TILO_OS_DIR/dev/disk-image.sh" "$TILO_IMAGE" "$OUTDIR" "${disk_args[@]}" \
  || die "the disk-image step failed; see the message above and $INSTALL_LOG"

# Publish the normal update image with the same authority sidecars as installer
# media. This runs only after the composefs seal converges; adding files under
# /boot cannot move that digest. A final image pass proves that invariant and
# ensures future bootc upgrades receive a prediction for their exact UKI.
require_prediction="${TILO_REQUIRE_PCR_PREDICTION:-0}"
allow_local_prediction="${TILO_ALLOW_LOCAL_PCR_SIGNING:-0}"
case "$require_prediction:$allow_local_prediction" in
  0:0|0:1|1:0|1:1) ;;
  *) die "TILO_REQUIRE_PCR_PREDICTION and TILO_ALLOW_LOCAL_PCR_SIGNING must be 0 or 1" ;;
esac
if [ "$require_prediction" = 1 ]; then
  _tilo_image_lto="$(podman image inspect --format '{{index .Labels "org.tilo.rust-lto"}}' "$TILO_IMAGE" 2>/dev/null || true)"
  [ "$_tilo_image_lto" = thin ] \
    || die "$TILO_IMAGE is labelled org.tilo.rust-lto='$_tilo_image_lto'; a publication ships thin-LTO binaries (TILO_RUST_LTO=thin)"
fi
if [ "$require_prediction" = 1 ] || [ "$allow_local_prediction" = 1 ]; then
  [ -n "${TILO_PCR_PREDICTION_SIGNER:-}" ] \
    || die "PCR prediction signing was requested but no TILO_PCR_PREDICTION_SIGNER is configured"
  "$TILO_OS_DIR/dev/sign-target-prediction.sh" "$TILO_IMAGE" "$TILO_PCR_PREDICTION_SIGNER"
  rm -rf "$TILO_OUTPUT/qcow2" "$TILO_OUTPUT"/manifest* 2>/dev/null || true
  "$TILO_OS_DIR/dev/disk-image.sh" "$TILO_IMAGE" "$OUTDIR" "${disk_args[@]}" \
    || die "adding /boot-only signed PCR prediction sidecars changed or invalidated the converged Tilo image"
fi

msg "DONE: $TILO_DISK (generation $TILO_GENERATION)"
ls -lh "$TILO_DISK"
