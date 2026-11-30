#!/usr/bin/env bash
# An agent on one of the person's Tilo boxes steering another of their boxes over MCP, end to
# end on real VMs (scripts/e2e-remote/run.py): this tree's dev disk (os-dev-disk-x86_64) booted
# by tilo-vm (tilo-vm-binary-x86_64) on libvirt, in a micro-VM with KVM.
#
# Box A is set up once (its person made by onboarding) and branched into box B with
# `tilo-vm vm branch`, so the two are two certified devices of one person; box C is another
# person's, and box D is A branched once more, a third device of the first person. They meet on
# the network tilo-vm gives the VMs of one host (a second NIC on loopback multicast, `tilolan0`,
# 198.18.0.0/16), with no DHCP and no DNS on it, so the boxes find each other the way two devices
# on a home network do.
#
#   e2e-remote.sh           what the e2e-remote check runs
#   e2e-remote.sh remote-use  what e2e-remote-use runs: A and B lend each other a camera, a
#                           microphone, a scanner and a game controller over the live link
#                           between them (scripts/e2e-remote/remote_use.py)
#   e2e-remote.sh remote-programs  what e2e-remote-programs runs: A opens a legacy program of
#                           B's through Remote and closes it again from either side
#                           (scripts/e2e-remote/open_programs.py)
#
# `t test e2e-remote --test hold`, or a scripts/e2e-remote/HOLD in the working tree, keeps the
# micro-VM and its guests up for an hour after the run, whatever its outcome, for `t vm ssh`
# (and `t vm extend`). A HOLD that holds an SSH public key lets that key's holder in as root:
# `t vm list`, then `t vm ssh VM -- -i KEY`; from there the boxes are `tilo-vm`'s, as the run's
# user.
set -euo pipefail

arch=x86_64
case ${1:-} in
  '') name=e2e-remote script=scripts/e2e-remote/run.py ;;
  remote-use) name=e2e-remote-use script=scripts/e2e-remote/remote_use.py ;;
  remote-programs) name=e2e-remote-programs script=scripts/e2e-remote/open_programs.py ;;
  *) echo "unknown scenario: $1" >&2; exit 2 ;;
esac
work=/var/tmp/$name
# The run writes its report and logs on the guest's own disk, and they are copied to the output
# share once it ends: a file held open on /target's virtio-fs share can turn EBADF mid-run.
outputs=${CARGO_TARGET_DIR:-/target}/$name
out=$work/out
check=/target/publish/os-dev-disk/$arch/disk
tilo_vm=/target/tilo-vm-bin/tilo-vm
run_user=acceptance
phase() { echo "$name: $1 at ${SECONDS}s"; }

bash tools/ci/install-packages.sh tools/ci/packages/vm-acceptance.txt tools/ci/packages/e2e-remote.txt
command -v virsh qemu-system-x86_64 qemu-img passt ssh sudo ip >/dev/null
phase 'tools ready'
# Three boxes of run.py's MEMORY_MB each run here: what this micro-VM has for them, for the log.
echo "e2e-remote: $(nproc) CPUs, $(awk '/MemTotal|MemAvailable/ {printf "%s %d MiB ", $1, $2/1024}' /proc/meminfo)"

./os/dev/assert-native-arch.sh "$arch"
python3 os/dev/probe-kvm.py "$arch" || {
  echo 'this node cannot create a KVM VM; the boxes never run under TCG' >&2
  exit 1
}

rm -rf "$work" "$outputs"
mkdir -p "$work" "$out" "$outputs"

disk=$check/disk.qcow2
[[ -s $disk && -s $check/image-digest ]] \
  || { echo "no installed dev disk in $check: the check needs os-dev-disk-$arch" >&2; exit 1; }
[[ -x $tilo_vm ]] || { echo "no $tilo_vm: the check needs tilo-vm-binary-$arch" >&2; exit 1; }
bash tools/ci/vm-host-programs.sh
commit=${TILO_ACCEPTANCE_COMMIT:-$(git rev-parse HEAD)}
echo "boxes from ${commit:0:12}'s dev image $(cat "$check/image-digest")"

# The installed disk is never booted: A's disk and C's are qcow2 overlays of it that the session
# user owns (B's is A's branch).
for box in a c; do
  qemu-img create -q -f qcow2 -F qcow2 -b "$disk" "$work/box-$box.qcow2"
done

# libvirt's session daemon runs as an unprivileged user, as on a workstation (vm-acceptance.sh).
id "$run_user" >/dev/null 2>&1 || useradd --create-home --shell /bin/bash "$run_user"
uid=$(id -u "$run_user")
install -d -m 0700 -o "$run_user" -g "$run_user" "/run/user/$uid"
[[ -w /dev/kvm && -r /dev/kvm ]] && [[ $(stat -c %a /dev/kvm) == 666 ]] || chmod 0666 /dev/kvm
install -d -o "$run_user" -g "$run_user" "/home/$run_user/.config" "/home/$run_user/.config/libvirt"
printf 'max_core = 0\n' > "/home/$run_user/.config/libvirt/qemu.conf"
chown "$run_user:" "/home/$run_user/.config/libvirt/qemu.conf"

# tilo-vm keeps its run receipts under the tree's target/dev-runs, which the session user writes.
mkdir -p target/dev-runs
chown -R "$run_user:" "$work" "$out" target/dev-runs
# The person's own session on this host, where adding a box as their device is confirmed
# (tools/ci/vm-host-person.sh): what each `tilo-vm vm start` answers its asking card through.
export TILO_HOST_CONTROL=/run/user/$uid/tilo-host-control.sock
keep=$(env | sed -n 's/^\(TILO_[A-Z0-9_]*\|T_[A-Z0-9_]*\)=.*/\1/p' | paste -sd, -)
as_user() { sudo -n -u "$run_user" -H --preserve-env="$keep" env "XDG_RUNTIME_DIR=/run/user/$uid" "PATH=$PATH" "$@"; }
caps=$(as_user virsh --connect qemu:///session capabilities)
grep -q "<domain type='kvm'" <<<"$caps" || { echo "libvirt's session daemon offers no KVM domain" >&2; exit 1; }
as_user bash tools/ci/vm-host-person.sh "$work/tilo-runtime.log"
phase 'host ready'

# Let the holder of the key in scripts/e2e-remote/HOLD into this micro-VM while it holds the
# boxes: t's attach agent relays `t vm ssh` to an sshd on the loopback that takes that key and
# nothing else, as os-vm.sh's VM is reached. Nothing listens on the node's network.
reach_held_boxes() {
  local key agent port=2200
  key=$(grep -m1 -E '^(ssh-ed25519|ssh-rsa|ecdsa-sha2-[a-z0-9-]+) ' scripts/e2e-remote/HOLD 2>/dev/null) \
    || { echo 'e2e-remote: HOLD names no SSH public key' >&2; return 1; }
  [[ -n ${T_ATTACH_URL:-} && -n ${T_ATTACH_TOKEN:-} ]] \
    || { echo 'e2e-remote: this t server gives the job no attach token' >&2; return 1; }
  rpm -q openssh-server >/dev/null 2>&1 \
    || dnf install -y --setopt=install_weak_deps=False openssh-server >/dev/null || return 1
  ssh-keygen -A >/dev/null || return 1
  install -d -m 0700 /root/.ssh /run/sshd
  printf '%s\n' "$key" > /root/.ssh/authorized_keys
  chmod 0600 /root/.ssh/authorized_keys
  /usr/sbin/sshd -o ListenAddress=127.0.0.1 -o Port="$port" -o PasswordAuthentication=no \
    -o PermitRootLogin=prohibit-password -o PidFile=/run/e2e-remote-sshd.pid || return 1
  agent=$work/t-attach-agent.py
  curl -fsS --retry 3 -H "authorization: Bearer $T_ATTACH_TOKEN" -o "$agent" \
    "${T_ATTACH_URL%/}/v1/attach-agent/agent.py" || return 1
  python3 -I "$agent" --label 'e2e-remote boxes' --lifetime 6600 --max 7000 \
    --ssh "tcp:127.0.0.1:$port" -- sleep 7000 >"$work/attach-agent.log" 2>&1 &
  sleep 3
  head -n 5 "$work/attach-agent.log" || true
  kill -0 $! 2>/dev/null || { echo 'e2e-remote: the attach agent ended' >&2; return 1; }
  echo 'e2e-remote: reachable while it holds the boxes: t vm list, then t vm ssh VM -- -i KEY'
}

args=(--work "$work" --out "$out" --commit "$commit" --tilo-vm /usr/local/bin/tilo-vm)
echo "e2e-remote: test filter: ${T_TEST_FILTER:-none}"
# A working tree holding scripts/e2e-remote/HOLD (never committed) holds the boxes too.
if [[ ${T_TEST_FILTER:-} == *hold* || -e scripts/e2e-remote/HOLD ]]; then
  args+=(--hold 3600)
  [[ ! -s scripts/e2e-remote/HOLD ]] || reach_held_boxes \
    || echo 'e2e-remote: the held boxes cannot be reached through t' >&2
fi
status=0
as_user env GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=safe.directory GIT_CONFIG_VALUE_0='*' \
  python3 "$script" "${args[@]}" || status=$?
cp -a "$out/." "$outputs/" || true
# A working tree holding scripts/e2e-remote/DEBUG (never committed) passes whatever the boxes did,
# so t keeps its outputs (the boxes' logs, shots and listings) to read.
if [[ -e scripts/e2e-remote/DEBUG ]]; then
  echo "e2e-remote: DEBUG: the run's status was $status; outputs kept"
  for f in "$out"/identity-*.json "$out"/targets-*.json; do
    [[ -f $f ]] && { echo "=== $(basename "$f")"; head -c 3000 "$f"; echo; }
  done
  for f in "$out"/session-log-*.txt; do
    # A log with none of these words is no failure of the run.
    [[ -f $f ]] && { echo "=== $(basename "$f")"; { grep -iE "setup|onboard|identity|first|ceremony|error|warn" "$f" || true; } | tail -n 120 | cut -c1-400; }
  done
  status=0
fi
[[ ! -f $out/report.md ]] || cat "$out/report.md"
phase 'done'
exit "$status"
