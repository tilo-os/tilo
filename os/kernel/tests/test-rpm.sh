#!/usr/bin/env bash
# Test the packaged payload, not a parallel pre-packaging build tree.
set -euo pipefail
# Forgejo's non-interactive runner PATH can omit the system administration
# directories even when kmod is installed there.
export PATH="/usr/local/sbin:/usr/sbin:/sbin:$PATH"
command -v modinfo >/dev/null
rpm_file=$(realpath "${1:?usage: test-rpm.sh KERNEL.rpm NEW_OUTPUT_DIRECTORY}")
out=${2:?new output directory required}
script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
test "$(rpm -qp --qf '%{NAME}' "$rpm_file")" = tilo-kernel-core
test "$(rpm -qp --qf '%{ARCH}' "$rpm_file")" = "$(uname -m)"
rpm -K "$rpm_file"
release=$(rpm -qp --qf '%{VERSION}' "$rpm_file")
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
mkdir "$tmp/stage"
(cd "$tmp/stage"; rpm2cpio "$rpm_file" | cpio -idm --quiet --no-absolute-filenames)
mapfile -t loopback_modules < <(find "$tmp/stage/lib/modules/$release" -type f \
  \( -name 'v4l2loopback.ko' -o -name 'v4l2loopback.ko.zst' \))
test "${#loopback_modules[@]}" -eq 1
test "$(modinfo -F name "${loopback_modules[0]}")" = v4l2loopback
test -n "$(modinfo -F signer "${loopback_modules[0]}")"
test -s "$tmp/stage/usr/share/licenses/tilo-kernel-core/v4l2loopback-COPYING"
tar -czf "$tmp/stage.tar.gz" -C "$tmp/stage" .
bash "$script_dir/boot-smoke.sh" "$tmp/stage.tar.gz" "$release" "$out"
if [[ -n ${TILO_TEST_PROFILE:-} ]]; then
    # Match the image's merged /usr layout. Keep the emulated boot above
    # independent of the board drivers, which QEMU cannot exercise.
    root=$tmp/stage
    mv "$root/lib" "$root/usr/lib"
    ln -s usr/lib "$root/lib"
    # Exercise the board build's firmware selection even for profiles with
    # no OEM files. Podman still needs a directory for the build context.
    repo=$(cd "$script_dir/../../.." && pwd)
    bash "$repo/tools/ci/publish/board-firmware.sh" "$TILO_TEST_PROFILE"
    firmware="$repo/os/hardware/firmware/$TILO_TEST_PROFILE"
    test -d "$firmware"
    mkdir "$tmp/modprobe.d"
    python3 "$script_dir/../../dev/prepare-hardware-profile.py" \
        --profile "$TILO_TEST_PROFILE" --root "$root" --kernel-version "$release" \
        --firmware-dir "$firmware" --target-update-ref registry.tilo.so/tilo/tilo:profile-test
    dtb=$(python3 "$repo/os/dev/uki-hardware-profile.py" "$root" "$release" "$(uname -m)")
    if [[ $TILO_TEST_PROFILE == apple-j274 && -n $dtb ]]; then
        echo "J274 must preserve the bootloader's device tree" >&2
        exit 1
    fi
    depmod -b "$root" "$release"
    add_drivers=
    # Read the dracut input produced by the image builder.
    # shellcheck source=/dev/null
    source "$root/etc/dracut.conf.d/41-tilo-hardware.conf"
    read -ra drivers <<< "$add_drivers"
    for driver in "${drivers[@]}"; do
        modprobe -C "$tmp/modprobe.d" -d "$root" -S "$release" --show-depends "$driver"
    done
    echo "TILO_KERNEL_PROFILE_OK profile=$TILO_TEST_PROFILE modular=${#drivers[@]}"
fi
sha256sum "$rpm_file" > "$out/rpm.sha256"
