#!/usr/bin/env bash
# Shared by the development and release cycles. Everything the host needs comes
# from the cached VM image and native tools, even on a worker with no network.
set -euo pipefail
export TILO_EFI_FIXTURES=/target/installer-efi
export TILO_PROFILE_ENCODER=/target/installer-cycle-tools/tilo-imager-profile
[[ -f $TILO_PROFILE_ENCODER && ! -L $TILO_PROFILE_ENCODER && -x $TILO_PROFILE_ENCODER ]]
TILO_PROFILE_ENCODER_SHA256=$(sha256sum "$TILO_PROFILE_ENCODER" | awk '{print $1}')
export TILO_PROFILE_ENCODER_SHA256
for tool in qemu-img qemu-io "qemu-system-$(uname -m)" tesseract convert sfdisk mkfs.ntfs ntfscp; do
  command -v "$tool" >/dev/null || { echo "installer host lacks $tool" >&2; exit 1; }
done
tesseract --list-langs | grep -Fx eng >/dev/null
"$TILO_VM_BIN" --help >/dev/null
[[ -c /dev/kvm && -r /dev/kvm && -w /dev/kvm ]]
# t mounts a 16 MiB /run. The ARM firmware variables alone occupy 64 MiB.
# Keep the directory private and short enough for the longest QMP socket.
# Nested t jobs have a private disk at /tmp. Writes to /var consume RAM.
work=$(mktemp -d /tmp/vm.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
export XDG_RUNTIME_DIR=$work TILO_INSTALLER_CYCLE_STORAGE="$work/storage"
if [[ $1 == --preflight ]]; then
  case $(uname -m) in
    aarch64) vars=/usr/share/edk2/aarch64/vars-template-pflash.raw ;;
    x86_64) vars=/usr/share/edk2/ovmf/OVMF_VARS_4M.qcow2 ;;
  esac
  # Write every byte, even where a sparse copy would fit a smaller mount.
  cp --sparse=never --reflink=never "$vars" "$XDG_RUNTIME_DIR/vars.img"
  cmp "$vars" "$XDG_RUNTIME_DIR/vars.img"
  # Exercise the same evidence filter as both installed-system tests.
  out="$work/evidence"
  mkdir "$out"
  die() { echo "$*" >&2; exit 1; }
  source os/dev/installer-cycle-lib.sh
  prove_secret_scrubber
  # Replay OCR from a disconnected view and a working one through the
  # same observer. Both frames have the right title.
  (
    shot_ocr() {
      printf '%s\n' "$frame" > "$out/observe.txt"
      printf '%s\n' "$out/observe.txt"
    }
    for failure in "This couldn’t be shown" "This couldn't be shown" "This couldnt be shown" \
      "the other side closed the connection" "This app stopped responding" "This app could not be opened"; do
      frame=$'Terminal\n'"$failure"
      if wait_screen broken Terminal 1 0 "" stop-at-view-error 2>"$work/diagnostic"; then
        die "a failed Terminal was accepted: $failure"
      fi
      grep -Fq "$failure" "$out/broken-view-error.txt"
    done
    frame='Cycle User Strip1 Terminal 2:51 AM'
    shot_ocr >/dev/null
    if screen_matches @terminal; then
      die "accepted the desktop strip before Terminal opened"
    fi
    strip=$frame
    frame+=$'\n---\nCycle User\n\nStrip1\n\nTerminal\n\n2:51 AM'
    shot_ocr >/dev/null
    if screen_matches @terminal; then
      die "accepted the sparse OCR of the strip while Terminal was blank"
    fi
    frame=$strip$'\n\nTerminal ~ Qos\n\n~ $'
    wait_screen working @terminal 1 0 "" stop-at-view-error
    test -s "$out/working.txt"
  )
  for kind in windows linux; do test -s "$TILO_EFI_FIXTURES/$kind.efi"; done
  qemu-img create -q -f qcow2 "$work/blank" 16M
  python3 os/dev/profile-installer-qcow2.py "$work/blank" "$work/profiled" \
    "$TILO_PROFILE_ENCODER" --hostname cycle-tilo --username tester --full-name 'Cycle User' \
    --locale en_US.UTF-8 --keyboard us --timezone UTC --filesystem btrfs
  printf 'Profile overlay verified in %ss on %s\n' "$SECONDS" "$(uname -m)"
  exit 0
fi
printf 'Installer host ready in %ss on %s\n' "$SECONDS" "$(uname -m)"
"$@"
