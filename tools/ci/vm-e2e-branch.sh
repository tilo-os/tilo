#!/usr/bin/env bash
# Branching a configured box, end to end, in real VMs (scripts/vm-e2e/branch.py): this tree's
# own dev disk (os-dev-disk-x86_64) booted with this tree's tilo-vm (tilo-vm-binary-x86_64) on
# libvirt, in a micro-VM on an x86-64 node with KVM, as vm-acceptance boots it.
#
#   vm-e2e-branch.sh        what e2e-branch runs
#
# box, a and b reach each other on the network tilo-vm gives the VMs of one host (a second NIC
# on loopback multicast, `tilolan0`), beside each one's own way out (passt).
#
# The report (report.md, report.json) and each VM's evidence land in /target/e2e-branch.
# `t test e2e-branch --test hold` (or `t dispatch e2e-branch --input hold=SECONDS`) keeps the
# micro-VM and its guests up after the steps, and lists them: `t vm list`, then `t vm console`.
set -euo pipefail

arch=x86_64
work=/var/tmp/e2e-branch
reports=/target/e2e-branch
check=/target/publish/os-dev-disk/$arch/disk
tilo_vm=/target/tilo-vm-bin/tilo-vm
run_user=acceptance
phase() { echo "e2e-branch: $1 at ${SECONDS}s"; }

bash tools/ci/install-packages.sh tools/ci/packages/vm-acceptance.txt tools/ci/packages/e2e-remote.txt
command -v virsh qemu-system-x86_64 qemu-img passt ssh sudo ip >/dev/null
echo "e2e-branch: $(nproc) CPUs, $(awk '/MemTotal|MemAvailable/ {printf "%s %d MiB ", $1, $2/1024}' /proc/meminfo)"
./os/dev/assert-native-arch.sh "$arch"
python3 os/dev/probe-kvm.py "$arch" || {
  echo 'this node cannot create a KVM VM; the branch check never runs under TCG' >&2
  exit 1
}

rm -rf "$work" "$reports"
mkdir -p "$work" "$reports"
disk=$check/disk.qcow2
[[ -s $disk && -s $check/image-digest ]] \
  || { echo "no installed dev disk in $check: the check needs os-dev-disk-$arch" >&2; exit 1; }
[[ -x $tilo_vm ]] || { echo "no $tilo_vm: the check needs tilo-vm-binary-$arch" >&2; exit 1; }
commit=${TILO_ACCEPTANCE_COMMIT:-$(git rev-parse HEAD)}
bash tools/ci/vm-host-programs.sh
echo "branching a box of ${commit:0:12}'s dev image $(cat "$check/image-digest")"

# The installed disk is never booted: box's disk is a qcow2 overlay of it the session user owns.
base="$work/tilo-dev-${commit:0:9}.qcow2"
qemu-img create -q -f qcow2 -F qcow2 -b "$disk" "$base"

# libvirt's session daemon runs as an unprivileged user, as on a workstation.
id "$run_user" >/dev/null 2>&1 || useradd --create-home --shell /bin/bash "$run_user"
uid=$(id -u "$run_user")
install -d -m 0700 -o "$run_user" -g "$run_user" "/run/user/$uid"
[[ -w /dev/kvm && -r /dev/kvm ]] && [[ $(stat -c %a /dev/kvm) == 666 ]] || chmod 0666 /dev/kvm
install -d -o "$run_user" -g "$run_user" "/home/$run_user/.config" "/home/$run_user/.config/libvirt"
printf 'max_core = 0\n' > "/home/$run_user/.config/libvirt/qemu.conf"
chown "$run_user:" "/home/$run_user/.config/libvirt/qemu.conf"
mkdir -p target/dev-runs
chown -R "$run_user:" "$work" "$reports" target

# The person's own session on this host, where adding a box as their device is confirmed
# (tools/ci/vm-host-person.sh): what each `tilo-vm vm start` answers its asking card through.
export TILO_HOST_CONTROL=/run/user/$uid/tilo-host-control.sock
as_user() { sudo -n -u "$run_user" -H env "XDG_RUNTIME_DIR=/run/user/$uid" "TILO_HOST_CONTROL=$TILO_HOST_CONTROL" "PATH=$PATH" "$@"; }
caps=$(as_user virsh --connect qemu:///session capabilities)
grep -q "<domain type='kvm'" <<<"$caps" || { echo "libvirt's session daemon offers no KVM domain" >&2; exit 1; }
as_user bash tools/ci/vm-host-person.sh "$work/tilo-runtime.log"
phase 'VM host ready'

hold=${T_INPUT_HOLD:-0}
[[ ${T_TEST_FILTER:-} != *hold* ]] || hold=3600
# A held run is reachable through t: `t vm list`, then `t vm console JOB` is a shell in the box
# (the guests there are `tilo-vm`'s as the run's user, and its journal is `journalctl`).
if ((hold > 0)); then
  bash tools/ci/hold-vm.sh "e2e-branch: the box, held" $((hold + 7200)) &
fi
# `t test e2e-branch --test boot` stops after the boxes' first boot and its checks.
extra=()
[[ ${T_TEST_FILTER:-} != *boot* ]] || extra+=(--boot-only)
# `t test e2e-branch --test sync` reboots box and a and edits each way six times more after S12.
[[ ${T_TEST_FILTER:-} != *sync* ]] || extra+=(--sync-rounds 6)
status=0
as_user env GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=safe.directory GIT_CONFIG_VALUE_0='*' \
  python3 scripts/vm-e2e/branch.py --disk "$base" --commit "$commit" --tilo-vm /usr/local/bin/tilo-vm \
  --out "$reports" --hold "$hold" "${extra[@]}" || status=$?
[[ ! -f $reports/report.md ]] || cat "$reports/report.md"
# What vm branch said (its admission of each branch, and how long it took) and each box's address
# on tilo-vm's network, pass or fail.
for f in "$reports"/data/S04-branch.txt "$reports"/data/lan-*.txt; do
  [[ -f $f ]] && { echo "== $(basename "$f")"; tail -n 40 "$f" | cut -c1-500; }
done
# A failed check keeps no outputs: its evidence (each box's boot journal of its device identity,
# the person's session where a step could not reach it) is printed here.
if (( status != 0 )); then
  # What the host person's shell shows (an asking card nobody answered stands there), and what
  # their daemon said of the boxes it reached.
  echo "== evidence: the host person's shell"
  { as_user tilo-control --socket "$TILO_HOST_CONTROL" raw '{"op":"list_targets","doing":"resolve"}' 2>&1 || true; } | head -c 6000
  echo "== evidence: the host person's daemon"
  { grep -aE 'WARN|ERROR' "$work/tilo-runtime.log" | grep -av 'reportgen\|records\|an app ended as it ran' || true; } | tail -n 120 | cut -c1-600
  for f in "$reports"/data/*-boot.txt "$reports"/data/*-session.txt "$reports"/data/*-session.log "$reports"/data/S03-box-person.txt "$reports"/data/*-actions.txt "$reports"/data/invoke-*.txt "$reports"/data/admission-*.txt; do
    [[ -f $f ]] || continue
    echo "== evidence: ${f##*/}"
    { grep -av 'FRAME-LIFECYCLE\|paint-stats' "$f" | tail -n 450 | cut -c1-1500; } || true
  done
fi
phase 'done'
exit "$status"
