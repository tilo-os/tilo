#!/usr/bin/env bash
# The OS image and its dev image as devices get them, in the job sandbox with a /dev/kvm of its
# own: image-os-vm-ARCH carries the emulator, its firmware and the tools the tracks drive a disk
# with. Nothing here holds a secret or publishes. A release's check, and the dev disk's; main's
# dev images need only os-dev-check-ARCH.
#
#   os-acceptance.sh ARCH IMAGE DISK OUT   IMAGE: os-image-ARCH's layout, DISK: os-dev-disk-ARCH's
#                                          output (the dev image installed); reports and logs into
#                                          OUT
#
# Three tracks run side by side, each booting throwaway overlays of the installed disk or the OS
# image's own UKI:
#
#   devices  a computer that joined a person with a ticket signs in to its desktop
#            (os/dev/test-joined-device-startup.sh); the ticket comes from a second
#            overlay of the same disk, and both share one private LAN
#   desktop  the installed desktop from the sign-in screen on (os/dev/test-installed-desktop.sh),
#            whose guest-side checks are os/tests/boot_units_check.sh,
#            os/tests/projection-boot-check.sh, os/tests/remote-use-boot-check.sh,
#            os/tests/h264-boot-check.py,
#            os/tests/session-context-check.sh, os/tests/input-hotplug-check.sh,
#            os/tests/installed-admin-actions.sh, os/tests/installed_atspi_apps.sh,
#            os/tests/native_atspi_smoke.sh, os/tests/recovery-boot-check.sh,
#            os/tests/booted_app_store.sh, os/tests/booted_app_update.sh,
#            os/tests/booted_flatpak_lifecycle.sh and os/tests/booted_app_host.sh
#   splash   the boot splash on a panel larger than the firmware's mode (os/dev/check-boot-splash.py)
set -euo pipefail
. "$(dirname -- "${BASH_SOURCE[0]}")/lib.sh"
cd "$repo_root"

arch=${1:?usage: os-acceptance.sh ARCH (IMAGE DISK | --published) OUT}
image=${2:?}
if [[ $image == --published ]]; then
  out=${3:?output directory}
  disk=$scratch/published.qcow2
else
  disk=${3:?}/disk/disk.qcow2
  out=${4:?}
  [[ -f $image/oci/index.json ]] || die "$image holds no image layout (oci/)"
  [[ -s $disk ]] || die "no installed disk at $disk"
fi
[[ $(uname -m) == "$arch" ]] || die "the $arch image is checked natively, not on $(uname -m)"
case $arch in
  x86_64) qemu=(edk2-ovmf qemu-system-x86-core qemu-device-display-virtio-vga qemu-device-display-virtio-gpu) ;;
  aarch64) qemu=(edk2-aarch64 qemu-system-aarch64-core qemu-device-display-virtio-gpu qemu-device-display-virtio-gpu-pci) ;;
  *) die "unknown architecture $arch" ;;
esac
[[ -c /dev/kvm ]] || die 'no /dev/kvm: the check needs requires = ["/dev/kvm"]'

# image-os-vm-ARCH carries what the tracks drive a disk with, from tools/ci/packages/os-vm.txt
# and qemu-ARCH.txt; a tool it lacks is a broken check, not a reason to reach a mirror.
missing=()
for p in dosfstools btrfs-progs systemd-container binutils socat qemu-img ipxe-roms-qemu sshpass \
  openssh-clients jq cryptsetup mtools zstd procps-ng "${qemu[@]}"; do
  rpm -q "$p" >/dev/null 2>&1 || missing+=("$p")
done
((${#missing[@]} == 0)) \
  || die "image-os-vm-$arch lacks ${missing[*]}: the packages are tools/ci/packages/os-vm.txt and qemu-$arch.txt"
use_cosign
rm -rf "$out"
mkdir -p "$out"
status=0

export TILO_VM_ARCH=$arch TMPDIR=/var/tmp TILO_USER=tester TILO_PASS=tilo

# A host without a usable render node boots the guests on the 2D virtio display; the
# compositor paints on the CPU there, and every check must pass either way.
export TILO_VM_DISPLAY=2d
for node in /dev/dri/renderD*; do
  [[ -c $node && -r $node && -w $node ]] && { TILO_VM_DISPLAY=gl; break; }
done

devices() {
  bash os/dev/test-joined-device-startup.sh "$disk" --out "$out/joined-device"
}
desktop() {
  bash os/dev/test-installed-desktop.sh "$disk" --out "$out/installed-desktop" --base-digest "$(cat "$image/digest")"
}
splash() {
  python3 os/dev/check-boot-splash.py --arch "$arch" --out "$out/boot-splash" "oci:$image/oci:tilo"
}

run_track() {
  case $1 in
    devices|desktop|splash) "$1" ;;
    # A focused desktop run has its own evidence and no full desktop verdict.
    *) bash os/dev/test-installed-desktop.sh "$disk" --out "$out/$1" "--$1-only" ;;
  esac
}

tracks=(devices desktop splash)
# A run asked for some of the tracks boots those (`--input tracks=desktop`); the default boots all.
if [[ -n ${T_INPUT_TRACKS:-} ]]; then
  read -r -a tracks <<< "$T_INPUT_TRACKS"
fi
for track in "${tracks[@]}"; do
  case $track in
    desktop|splash) [[ $image != --published ]] || die "$track needs a local image layout" ;;
    devices) ;;
    admin|browser|call|flatpak|notes|history|input|store|updates) (( ${#tracks[@]} == 1 )) || die "run tracks=$track alone; desktop includes it" ;;
    *) die "unknown track: $track" ;;
  esac
done
if [[ $image == --published ]]; then
  bash tools/ci/publish/os-dev-fetch.sh "$arch" "$disk"
fi
pids=()
failed=()
for track in "${tracks[@]}"; do
  (
    # With pipefail, the shared ERR trap would blame sed for every guest
    # failure. Keep the pipeline status for wait and the guest's own cause.
    trap - ERR
    run_track "$track" 2>&1 | tee "$out/$track.log" | sed -u "s/^/[$track] /"
  ) &
  pids+=("$!")
done
for i in "${!tracks[@]}"; do
  if wait "${pids[$i]}"; then
    echo "ok    ${tracks[$i]}"
  else
    echo "FAIL  ${tracks[$i]} (its log: $out/${tracks[$i]}.log)"
    failed+=("${tracks[$i]}")
    status=1
  fi
done
# A failed check keeps no outputs, so the guests' own account of a failure goes to the log:
# the end of each session's journal and compositor log the checks collected, and the sign-in
# side of it (greetd's journal and what the session left in its runtime directory), without
# the periodic frame counters and SSH logins that would fill it.
if ((status != 0)); then
  while IFS= read -r -d '' evidence; do
    printf '\n--- %s (last 80 lines of what it said)\n' "${evidence#"$out"/}"
    # A log with no lines left after filtering is valid. Keep printing the
    # other evidence and the track's failure under errexit and pipefail.
    sed -E '/^(paint-stats|frames)[:=]|sshd-session\[/d' "$evidence" | tail -n 80
  done < <(find "$out" -type f \
    \( -name '*session-journal.txt' -o -name '*compositor-session.log' \
       -o -name '*greetd-journal.txt' -o -name '*signin-journal.txt' \
       -o -name '*session-scope.txt' -o -name '*greeter-input.txt' \
       -o -name '*runtime-service-journal.txt' \) -print0 | sort -z)
  # A frozen compositor's record opens with its main thread, the one that froze.
  while IFS= read -r -d '' evidence; do
    printf '\n--- %s (first 80 lines)\n' "${evidence#"$out"/}"
    head -n 80 "$evidence"
  done < <(find "$out" -type f -name '*compositor-freeze.log' -size +0 -print0 | sort -z)
  # Last, after every piece of evidence above: the sentence the track itself
  # failed on, so a red ends on its cause rather than on a journal it kept.
  for track in "${failed[@]}"; do
    case $track in
      devices) failure="$out/joined-device/failure.txt" ;;
      desktop) failure="$out/installed-desktop/failure.txt" ;;
      splash) continue ;;
      *) failure="$out/$track/failure.txt" ;;
    esac
    [ -s "$failure" ] || continue
    printf '\n--- %s\n' "${failure#"$out"/}"
    cat "$failure"
  done
fi
exit "$status"
