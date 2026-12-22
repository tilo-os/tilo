#!/usr/bin/env bash
# The complete graphical installation cycle on a release installer medium.
#
#   installer-release-cycle.sh MEDIUM_DIR OUT [MODE]
#
# MEDIUM_DIR is tools/ci/publish/installer-release-medium.sh's output. Each mode runs
# os/dev/test-installer-cycle.sh, which drives the live installer only through the actions its
# console publishes, unlocks the installed encrypted target after a cold power cycle, and reads
# the installed desktop's first login off the framebuffer:
#
#   erase               the medium installs over the target disk
#   prepared-alongside  the medium reuses a prepared Tilo boot and root beside foreign Windows
#                       and Linux filesystems, which must stay byte-for-byte unchanged
#   guided-alongside    the medium appends its own partitions after the foreign ones, leaving
#                       their shared ESP untouched
#
# The three modes are what a release verifies: an installer that only stands alone is not the
# installer people run beside the system they already have.
set -euo pipefail
. "$(dirname -- "${BASH_SOURCE[0]}")/publish/lib.sh"
cd "$repo_root"

medium=${1:?usage: installer-release-cycle.sh MEDIUM_DIR OUT [MODE]}
out=${2:?}
selection=${3:-all}
case $selection in
  all|erase|prepared-alongside|guided-alongside) ;;
  *) die "unknown installation mode: $selection" ;;
esac
[[ -f $medium/disk.qcow2 ]] || die "$medium holds no installer medium"
[[ -f $medium/disk.qcow2.hardware.json ]] || die "$medium carries no media provenance"

rm -rf "$out"
mkdir -p "$out"
storage="${TILO_INSTALLER_CYCLE_STORAGE:-/var/tmp/tilo-installer-cycle-$$}"
rm -rf "$storage"
mkdir -p "$storage"

# The sandbox has the pinned profile encoder and EFI fixtures before the first boot.
: "${TILO_PROFILE_ENCODER:?run through installer-cycle-host.sh}"
: "${TILO_PROFILE_ENCODER_SHA256:?missing profile encoder digest}"
export TILO_VM_DISPLAY=2d TILO_ACCEL=kvm TILO_DISTROBOX= TILO_MEM="${TILO_MEM:-6144}"
printf 'Installer VM memory %s MiB, host %s MiB\n' "$TILO_MEM" "$(awk '/^MemTotal:/ {print int($2/1024)}' /proc/meminfo)"
# The nested ARM guest can take longer than the interactive two-minute
# startup limit to open a cold target. Keep the boot and login checks intact.
export TILO_QEMU_START_SECS="${TILO_QEMU_START_SECS:-600}"
export TILO_BOOT_WAIT_SECS="${TILO_BOOT_WAIT_SECS:-1800}"
export TILO_INSTALLER_CYCLE_MAX_INSTALL_SECONDS="${TILO_INSTALLER_CYCLE_MAX_INSTALL_SECONDS:-3600}"
export TILO_INSTALLER_CYCLE_STORAGE="$storage"
export TILO_VM_CYCLE="installer-release-cycle-${T_COMMIT:0:12}"

cycle() {
  local mode=$1
  [[ $selection == all || $selection == "$mode" ]] || return 0
  local cycle_id="installer-release-cycle-${T_COMMIT:0:12}-$mode"
  shift
  printf '=== %s\n' "$mode"
  TILO_VM_CYCLE="$cycle_id" \
    bash os/dev/test-installer-cycle.sh "$medium/disk.qcow2" \
      --graphics software "$@" --out "$out/$mode" \
    || die "the $mode installation cycle failed"
  test "$(cat "$out/$mode/verdict.txt")" = PASS \
    || die "the $mode cycle ended '$(cat "$out/$mode/verdict.txt" 2>/dev/null)', expected PASS"
  # The stopped VM's evidence is under out. Its encrypted disk and
  # overlays would otherwise compete with the next mode for scratch space.
  rm -rf -- "$storage/vm-cycles/$cycle_id"
}
cycle erase
cycle prepared-alongside --prepared-alongside
cycle guided-alongside --guided-alongside

rm -rf "$storage"
printf 'Installation checks passed (%s)\n' "$selection"
