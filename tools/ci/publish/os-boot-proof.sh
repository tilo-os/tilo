#!/usr/bin/env bash
# Boot the disk the release install sealed, on the worker's native KVM.
# All firmware and disk writes stay in this proof's private directory.
set -euo pipefail
disk=${1:?usage: os-boot-proof.sh DISK OUT}
out=${2:?}
[[ -s $disk && -c /dev/kvm && -w /dev/kvm ]] || { echo 'Boot proof needs the installed disk and KVM' >&2; exit 1; }
mkdir -p "$out"
work=$(mktemp -d /var/tmp/boot.XXXXXXXX)
export XDG_RUNTIME_DIR=$work TILO_RUN=$work/run TILO_DISK=$work/boot.qcow2
export TILO_MEM=6144 TILO_SMP=4 TILO_BOOT_WAIT_SECS=420 TILO_DISTROBOX=
export TILO_VM_ARCH
TILO_VM_ARCH=$(uname -m)
cleanup() {
  bash os/dev/vm.sh stop >/dev/null 2>&1 || true
  rm -rf -- "$work"
}
trap cleanup EXIT
qemu-img create -q -f qcow2 -F qcow2 -b "$(realpath -e "$disk")" "$TILO_DISK"
bash os/dev/vm.sh boot --2d
booted=0
bash os/dev/vm.sh wait && booted=1
# A failed unit writes [FAILED] to the serial console even if greetd starts.
tr -d '\000\r' < "$TILO_RUN/serial.log" | sed 's/\x1b\[[0-9;]*[A-Za-z]//g' > "$out/serial.log"
if grep -aq 'FAILED' "$out/serial.log"; then
  echo 'FAIL  units failed while booting'
  grep -a 'FAILED' "$out/serial.log"
  exit 1
fi
if (( ! booted )); then
  echo 'FAIL  the installed image did not reach an interactive greeter'
  tail -n 80 "$out/serial.log"
  exit 1
fi
echo 'ok    the installed image boots to a greeter that accepts input'
echo 'ok    no unit failed while it booted'
