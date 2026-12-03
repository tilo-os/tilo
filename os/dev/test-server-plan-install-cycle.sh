#!/usr/bin/env bash
# The server plan install cycle: a Linux machine planned as a Tilo Server by
# another of the person's devices installs it unattended, from a staged
# installer handed over with the machine's plan and single-use token, and then
# opens its encrypted disk with the consent of the owner's device — on its
# first boot and again after a restart — with nobody at its screen and no TPM.
#
#   ./os/dev/test-server-plan-install-cycle.sh \
#       (--bundle-dir EXPORT_DIR | --installer-disk DISK) --imager PATH \
#       --owner-disk DEV_DISK --retained-image PATH \
#       [--release-tag imager-vX.Y.Z] [--out DIRECTORY] \
#       [--development-layers DIRECTORY] [--medium-layers DIRECTORY] \
#       [--owner-layers DIRECTORY]
#
# One OVMF guest boots a real retained Fedora (Fedora Cloud Base, UEFI) with a
# second, empty disk. --retained-image is that machine prepared ahead of the
# run by os/dev/prepare-server-plan-retained.sh: cloud-init done, its root
# grown, its staging tools installed. The cycle backs a per-cycle overlay with
# it and injects the cycle's SSH key through a small NoCloud seed on that boot.
# The staging helper starts in a privileged container on the guest — the way a
# machine with no bootable medium stages from its live system — and names the
# second disk by its serial, never by a path. The staged live installer finds
# the machine's plan and ticket in its handoff and installs Tilo Server with
# nobody at the screen.
#
# A second guest is the owner's device: the dev disk's session, started
# headless with the throwaway identity a development profile mints. It plans
# the machine (`tilo machine add`) to hold one of its workspaces as a store, serves the ticket the machine joins with,
# approves its unlock keyslot, holds the key the install hands over, lets the first boot and the restart after
# `tilo server set-default-start` unlock its disk, and reads the recovery key
# back with `tilo server recovery-key`.
#
# With --development-layers, the staging request also carries a directory of
# component layers (`tilo-vm layer-pack --incoming`): they ride beside the plan
# and the token into the staged root, and the installed development server
# applies them at its first boot, before its services start. With
# --medium-layers, the request carries another such directory, staged apart, and
# the development live medium applies it to its own root before its installer
# starts: a program the installer runs from the medium reaches it without the
# sealed medium being rebuilt. With --owner-layers, the owner's device applies
# such a directory the same way (`tilo-device-step apply-incoming`) before its
# session starts.
#
# Evidence: every stage is recorded under OUT/evidence; serials that may hold
# a secret are never copied. As the run ends, a failure included, each guest's
# serial and QEMU logs are copied to OUT/<guest>-serial.log and
# OUT/<guest>-qemu.log, the owner's profile logs to OUT/owner-logs.tar, the
# owner's device daemon's own log to OUT/owner-device-daemon.log, and
# OUT/evidence/verdict.json names the phase it ended in. Nothing a guest
# wrote is deleted, so a failure can be read again afterwards.
set -euo pipefail

dev_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$dev_dir/../.." && pwd)"
vm="$dev_dir/vm.sh"

die() { printf 'server plan install cycle: %s\n' "$*" >&2; exit 1; }
note() { printf 'server plan install cycle: %s\n' "$*" >&2; }
usage() { sed -n '2,/^set -euo pipefail/{/^set -euo pipefail/!p}' "$0" >&2; exit 2; }

bundle_dir="" installer_disk="" imager="" owner_disk="" development_layers="" medium_layers="" owner_layers=""
retained_image="" out=""
release_tag="${TILO_INTERNAL_CYCLE_RELEASE_TAG:-imager-v0.0.0}"
while [ "$#" -gt 0 ]; do
  case "$1" in
    --bundle-dir) bundle_dir="${2:-}"; shift 2 ;;
    --installer-disk) installer_disk="${2:-}"; shift 2 ;;
    --imager) imager="${2:-}"; shift 2 ;;
    --owner-disk) owner_disk="${2:-}"; shift 2 ;;
    --retained-image) retained_image="${2:-}"; shift 2 ;;
    --release-tag) release_tag="${2:-}"; shift 2 ;;
    --development-layers) development_layers="${2:-}"; shift 2 ;;
    --medium-layers) medium_layers="${2:-}"; shift 2 ;;
    --owner-layers) owner_layers="${2:-}"; shift 2 ;;
    --out) out="${2:-}"; shift 2 ;;
    -h|--help) usage ;;
    *) printf 'unknown option: %s\n' "$1" >&2; usage ;;
  esac
done

[ -n "$bundle_dir$installer_disk" ] && [ -z "$bundle_dir" -o -z "$installer_disk" ] \
  || die 'pass exactly one of --bundle-dir or --installer-disk'
[ -f "$owner_disk" ] || die "--owner-disk must name the dev disk: $owner_disk"
[[ "$release_tag" =~ ^imager-v[0-9]+\.[0-9]+\.[0-9]+$ ]] || die '--release-tag must be imager-vMAJOR.MINOR.PATCH'
# The machine the proof boots is prepared once and cached by the check that
# runs os/dev/prepare-server-plan-retained.sh; this cycle never repeats that
# first boot and has no second way to make it.
[ -f "$retained_image" ] || die "--retained-image must name the prepared retained Fedora (t check server-plan-retained), missing: ${retained_image:-no path}"
[ ! -L "$retained_image" ] || die "--retained-image must name the prepared image itself, not a link: $retained_image"

export TILO_VM_ARCH="${TILO_VM_ARCH:-$(uname -m)}"
[ "$TILO_VM_ARCH" = x86_64 ] || die 'the server plan cycle uses the x86_64 Fedora Cloud Base image'

required=(qemu-img sfdisk mkfs.vfat mcopy ssh ssh-keygen tar python3 sha256sum truncate jq)
for tool in "${required[@]}"; do
  command -v "$tool" >/dev/null 2>&1 || die "missing required tool: $tool"
done
[ "${TILO_ACCEL:-auto}" = tcg ] || { [ -c /dev/kvm ] && [ -r /dev/kvm ] && [ -w /dev/kvm ]; } \
  || die '/dev/kvm is not usable (set TILO_ACCEL=tcg only for a deliberately slow diagnostic pass)'

out="${out:-$PWD/server-plan-install-cycle-artifacts}"
mkdir -p "$out"
out="$(cd "$out" && pwd)"
evidence="$out/evidence"
mkdir -p "$evidence"
export TILO_VM_CYCLE="${TILO_VM_CYCLE:-server-plan-cycle-$$}"
# Each VM's run directory holds Unix sockets, whose paths a kernel bounds at
# 108 bytes, so keep this beside the artifacts under a short name.
storage="${TILO_SERVER_CYCLE_STORAGE:-$(dirname "$out")/.plan-cycle-$TILO_VM_CYCLE}"
mkdir -p "$storage"
cycle_dir="$storage"
mkdir -p "$cycle_dir"

export TILO_BOOT_WAIT_SECS="${TILO_BOOT_WAIT_SECS:-1800}"
export TILO_USER="${TILO_USER:-tester}"
export TILO_PASS="${TILO_PASS:-tilo}"
server_dir="$cycle_dir/server-vm"
owner_dir="$cycle_dir/owner-vm"
mkdir -p "$server_dir" "$owner_dir"
server_port="${TILO_SERVER_CYCLE_SSH_PORT:-22240}"
owner_port="${TILO_SERVER_CYCLE_OWNER_SSH_PORT:-22241}"
owner_root=/var/tmp/tilo-server-plan-owner
owner_driver=$owner_root/driver.sh
server_name=cycle-server

# The guest VM, through this toolkit's SSH: the retained Fedora's own key.
server_ssh_key="$storage/ssh/id_ed25519"
server() {
  ssh -i "$server_ssh_key" -p "$server_port" -o StrictHostKeyChecking=no \
    -o UserKnownHostsFile=/dev/null -o ConnectTimeout=5 -o LogLevel=ERROR \
    -o BatchMode=yes cycle@127.0.0.1 "$@"
}
# The machine under installation, booted from the retained Fedora.
# The machine and the owner device share this check's own VM, whose kernel
# has a little under 8 GiB: a guest of 8 GiB beside the owner is refused its
# memory outright, and QEMU stops before the firmware prints a line.
server_vm() {
  TILO_RUN="$server_dir" TILO_SSH_PORT="$server_port" \
    TILO_MEM="${TILO_SERVER_CYCLE_SERVER_MEM:-4096}" "$vm" "$@"
}
# The owner device, booted from the dev disk.
owner() {
  TILO_RUN="$owner_dir" TILO_SSH_PORT="$owner_port" \
    TILO_MEM="${TILO_SERVER_CYCLE_OWNER_MEM:-4096}" "$vm" "$@"
}
# A command in the owner's private profile on that guest.
# Every guest command is bounded: a guest that accepts the connection and
# never answers would otherwise hold the cycle until its own timeout.
owner_profile() {
  TILO_SSH_BOUND="${TILO_SSH_BOUND:-660}" owner ssh "bash $owner_driver $owner_root $*"
}
owner_cmd() {
  TILO_SSH_BOUND="${TILO_SSH_BOUND:-600}" owner ssh "bash $owner_driver $owner_root cmd $(printf '%q ' "$@")"
}
# The owner's screen, pressed as the person at it.
owner_control() {
  TILO_SSH_BOUND="${TILO_SSH_BOUND:-120}" owner ssh "bash $owner_driver $owner_root control $(printf '%q ' "$@")"
}

wait_server_ssh() {
  local attempts="${1:-180}" i
  for i in $(seq 1 "$attempts"); do
    TILO_SSH_BOUND=10 server true >/dev/null 2>&1 && return 0
    server_vm status | grep -q '^running' || return 1
    sleep 5
  done
  return 1
}
wait_owner_ssh() {
  local attempts="${1:-180}" i
  for i in $(seq 1 "$attempts"); do
    TILO_SSH_BOUND=10 owner ssh true >/dev/null 2>&1 && return 0
    owner status 2>/dev/null | grep -q '^running' || return 1
    sleep 2
  done
  return 1
}

# What a guest said on its serial line, where a boot that never answered
# explains itself.
serial_tail() {
  local label=$1 vm_dir=$2
  [ ! -f "$vm_dir/serial.log" ] || {
    printf -- '--- %s serial (last 60 lines):\n' "$label" >&2
    tr -d '\000' < "$vm_dir/serial.log" | tail -n 60 >&2 || true
  }
}

phase=setup
copy_logs() {
  local label=$1 vm_dir=$2
  [ ! -f "$vm_dir/serial.log" ] || tr -d '\000' < "$vm_dir/serial.log" > "$out/$label-serial.log"
  [ ! -f "$vm_dir/qemu.log" ] || cp -f "$vm_dir/qemu.log" "$out/$label-qemu.log"
}
copy_owner_profile() {
  # The profile's logs only: its identity holds the person's private keys.
  owner ssh "cd $owner_root && tar -cf - logs 2>/dev/null" \
    > "$out/owner-logs.tar" 2>/dev/null || true
  # The device daemon's own log, apart from the bundle and without a line that
  # may hold a secret: what it refused is what explains a run that never got an
  # answer it waited for.
  owner ssh "cat $owner_root/logs/device-daemon.log 2>/dev/null" 2>/dev/null \
    | grep -viE 'recovery[ _-]?key|token' > "$out/owner-device-daemon.log" || true
  # What still waits for the person on their device when the run ends.
  owner_cmd tilo read invocations/workspace --json > "$out/owner-asked.json" 2>&1 || true
}
cleanup() {
  local rc=$?
  trap - EXIT
  # A person-driven install shows its one-time recovery key on the serial
  # (os/dev/test-internal-install-cycle.sh withholds that serial); a planned
  # install hands the key to the owner's devices and prints none. Its serial
  # is what says why an install never asked the owner anything, so it is
  # kept, without a line that names a recovery key all the same.
  copy_logs server "$server_dir" || true
  if [ -f "$out/server-serial.log" ]; then
    grep -viE 'recovery[ _-]?key' "$out/server-serial.log" > "$out/server-serial.kept" || true
    mv -f "$out/server-serial.kept" "$out/server-serial.log"
  fi
  copy_logs owner "$owner_dir" || true
  TILO_SSH_BOUND=30 copy_owner_profile || true
  TILO_SSH_BOUND=30 owner_profile stop >/dev/null 2>&1 || true
  owner stop >/dev/null 2>&1 || true
  server_vm stop >/dev/null 2>&1 || true
  printf '{"exit_status":%d,"phase":"%s"}\n' "$rc" "$phase" > "$evidence/verdict.json"
  exit "$rc"
}
trap cleanup EXIT

mark_step() {
  python3 - "$evidence/steps.jsonl" "$1" "$2" <<'PY'
import json, sys, time
path, step, status = sys.argv[1:]
with open(path, 'a', encoding='utf-8') as handle:
    handle.write(json.dumps({'step': step, 'status': status,
                             'at': int(time.time())}, sort_keys=True) + '\n')
PY
}

# --- inputs: the server installer and the test imager that names it ----------
phase=inputs
if [ -n "$installer_disk" ]; then
  [ -f "$installer_disk" ] || die "installer disk not found: $installer_disk"
  bundle_dir="$storage/bundle-export"
  rm -rf "$bundle_dir"
  "$dev_dir/export-internal-bundle.sh" "$installer_disk" "$TILO_VM_ARCH" "$release_tag" "$bundle_dir" >/dev/null
fi
manifest="$bundle_dir/bundle/tilo-internal-installer-$TILO_VM_ARCH.json"
esp_image="$bundle_dir/bundle/tilo-internal-installer-$TILO_VM_ARCH-esp.img"
root_image="$bundle_dir/bundle/tilo-internal-installer-$TILO_VM_ARCH-root.img"
for file in "$manifest" "$esp_image" "$root_image"; do
  [ -f "$file" ] && [ ! -L "$file" ] || die "bundle file missing: $file"
done
[ "$(jq -r .release_id "$manifest")" = "$release_tag" ] \
  || die "the bundle was exported as $(jq -r .release_id "$manifest"), not $release_tag"
manifest_sha256="$(sha256sum "$manifest" | awk '{print $1}')"
if [ -z "$imager" ]; then
  imager="$storage/imager"
  rm -f "$imager"
  "$dev_dir/build-internal-cycle-imager.sh" "$bundle_dir" "$release_tag" "$imager" >/dev/null
fi
[[ "$imager" = /* ]] && [ -f "$imager" ] && [ -x "$imager" ] || die '--imager must be an absolute executable'
grep -aFq "$manifest_sha256" "$imager" \
  || die "the imager's compiled-in catalog does not name this bundle"
jq -n --arg tag "$release_tag" --arg manifest "$manifest_sha256" \
  --arg imager "$(sha256sum "$imager" | awk '{print $1}')" \
  --arg retained "$(sha256sum "$retained_image" | awk '{print $1}')" \
  '{release_tag:$tag,manifest_sha256:$manifest,imager_sha256:$imager,retained_image_sha256:$retained}' \
  > "$evidence/01-inputs.json"
mark_step 01-inputs ok

# --- the owner device: a development profile with a throwaway identity -------
phase=owner
qemu-img create -f qcow2 -F qcow2 -b "$(cd "$(dirname "$owner_disk")" && pwd)/$(basename "$owner_disk")" \
  "$owner_dir/disk.qcow2" >/dev/null
owner boot --disk "$owner_dir/disk.qcow2" --2d --no-tpm || die 'the owner device did not start'
wait_owner_ssh 120 || {
  owner status >&2 2>&1 || true
  serial_tail owner "$owner_dir"
  die 'the owner device did not accept SSH'
}
owner ssh 'mkdir -p /var/tmp' >/dev/null
owner ssh "mkdir -p $owner_root" >/dev/null
owner ssh "cat > $owner_driver" < "$dev_dir/server-plan-owner.sh" \
  || die 'the owner driver did not reach the guest'
if [ -n "$owner_layers" ]; then
  # The components this run rebuilt, applied as a developer swaps them into a
  # device: vm-scope layers go through `tilo-device-step apply-incoming`;
  # session-scope layers (which need a greetd device session to merge VM-wide)
  # unpack into $owner_root/layers so server-plan-owner.sh runs them ahead of /usr.
  [ -d "$owner_layers" ] || die "--owner-layers must name a directory: $owner_layers"
  owner ssh "printf '%s\\n' '$TILO_PASS' | sudo -S -p '' install -d -m 0700 /var/lib/tilo-vm/incoming && mkdir -p $owner_root/layers" \
    || die 'the owner device has no tilo-vm state to take layers into'
  has_vm_layers=0
  for layer in "$owner_layers"/*.tar; do
    [ -f "$layer" ] && [ ! -L "$layer" ] || continue
    comp="$(basename "$layer" .tar)"
    prov="$owner_layers/$comp.json"
    [ -f "$prov" ] && [ ! -L "$prov" ] || die "--owner-layers is missing provenance for $comp"
    scope="$(python3 -c 'import sys, tomllib; c = next((x for x in tomllib.load(open(sys.argv[1], "rb"))["component"] if x["name"] == sys.argv[2]), {}); print(c.get("scope", "vm"))' "$dev_dir/../components.toml" "$comp")"
    if [ "$scope" = "session" ]; then
      owner ssh "tar -xf - -C $owner_root/layers" < "$layer" \
        || die "the owner device did not unpack session layer $comp"
      owner ssh "if [ -d $owner_root/layers/usr/libexec/tilo ]; then for b in /usr/libexec/tilo/*; do [ -e $owner_root/layers/usr/libexec/tilo/\$(basename \"\$b\") ] || ln -s \"\$b\" $owner_root/layers/usr/libexec/tilo/\$(basename \"\$b\"); done; fi" \
        || die "the owner device could not link sibling helpers beside $comp"
      note "the owner profile unpacked session layer $comp"
    else
      has_vm_layers=1
      for f in "$layer" "$prov"; do
        owner ssh "cat > /var/tmp/$(basename "$f")" < "$f" \
          || die "the owner device did not take $(basename "$f")"
        owner ssh "printf '%s\\n' '$TILO_PASS' | sudo -S -p '' install -m 0600 /var/tmp/$(basename "$f") /var/lib/tilo-vm/incoming/ && rm -f /var/tmp/$(basename "$f")" \
          || die "the owner device did not stage $(basename "$f")"
      done
    fi
  done
  if [ "$has_vm_layers" = 1 ]; then
    TILO_SSH_BOUND=600 owner ssh "printf '%s\\n' '$TILO_PASS' | sudo -S -p '' /usr/libexec/tilo/tilo-device-step apply-incoming --dir /var/lib/tilo-vm/incoming" \
      > "$evidence/02-owner-layers.txt" 2>&1 \
      || { cat "$evidence/02-owner-layers.txt" >&2; die 'the owner device did not apply its layers'; }
    cat "$evidence/02-owner-layers.txt" >&2
  fi
fi
note 'the owner device is up'
owner_profile start || die 'the owner profile did not start'
owner_profile wait || die 'the owner session did not answer'
note 'the owner session answers'
mark_step 02-owner ok

# The person plans the machine: the plan goes into their Servers workspace,
# and the single-use token stays on this device, in a file only it reads.
# The session's workspace service comes up after its control socket, so ask
# the same actions a cheap question first and give it a bound to answer in.
for attempt in $(seq 1 12); do
  TILO_SSH_BOUND=30 owner_cmd tilo machine list >/dev/null 2>&1 && break
  sleep 5
done
# The machine holds a workspace the person made, as a store of its ciphertext. Their
# Servers workspace is not one: every server of theirs takes part in it as a key holder.
owner_cmd tilo do 'account/workspaces#create' name='Cycle store' --json > "$evidence/03-workspace.json" 2>&1 \
  || { cat "$evidence/03-workspace.json" >&2; die "the owner could not make a workspace for the machine to hold"; }
held_workspace="$(jq -r '.result.workspace.id // empty' "$evidence/03-workspace.json")"
[ -n "$held_workspace" ] || { cat "$evidence/03-workspace.json" >&2; die "the owner's new workspace has no id"; }
owner_cmd tilo machine add --os server --name "$server_name" \
  --disk serial:tilo-install-target --network dhcp --unlock owner-device \
  --updates stable --hold "$held_workspace:store" --token-file "$owner_root/machine.token" \
  > "$evidence/03-plan.txt" 2>&1 \
  || {
    cat "$evidence/03-plan.txt" >&2
    TILO_SSH_BOUND=30 owner ssh "tail -n 120 $owner_root/logs/session.log" >&2 2>&1 || true
    # What the daemon and the session were doing while the plan went
    # unanswered, kept with the profile's logs.
    TILO_SSH_BOUND=400 owner_profile diagnose >&2 2>&1 || true
    die 'the machine could not be planned'
  }
plan_id="$(sed -n 's/^plan \([0-9a-f]\{32\}\).*/\1/p' "$evidence/03-plan.txt" | head -n 1)"
[[ "$plan_id" =~ ^[0-9a-f]{32}$ ]] || die "the plan's id is not in the command's answer: $(cat "$evidence/03-plan.txt")"
owner_cmd tilo --json machine show "$plan_id" > "$evidence/03-plan-entry.json" 2>&1 \
  || { cat "$evidence/03-plan-entry.json" >&2; die 'the plan entry could not be read back'; }
jq -e '.result.plan as $plan
  | $plan.plan == $id and ($plan.open | length == 0)' --arg id "$plan_id" \
  "$evidence/03-plan-entry.json" >/dev/null \
  || die 'the plan entry is not the complete plan the machine installs from'
jq '.result.plan' "$evidence/03-plan-entry.json" > "$storage/plan.json"
owner ssh "cat $owner_root/machine.token" > "$storage/machine.token" \
  || die 'the token could not be taken from the owner device'
chmod 0600 "$storage/machine.token" "$storage/plan.json"
note "the machine is planned: $plan_id"
mark_step 03-plan ok

# --- the machine: retained Fedora with an empty second disk ------------------
phase=retained-setup
# The prepared retained Fedora is this cycle's backing file: cloud-init done,
# root grown, staging tools installed (os/dev/prepare-server-plan-retained.sh).
# The overlay carries this cycle's writes and keeps the cached image pristine.
retained="$cycle_dir/retained.qcow2"
qemu-img create -f qcow2 -F qcow2 -b "$(realpath "$retained_image")" "$retained" >/dev/null
target_disk="$cycle_dir/target.qcow2"
target_gib="${TILO_SERVER_CYCLE_TARGET_GIB:-128}"
qemu-img create -f qcow2 "$target_disk" "${target_gib}G" >/dev/null
# The installed system gets what the staging partitions the bundle asks for
# leave of the disk, less a GiB for the partition table and alignment.
staging_bytes="$(jq '[.components[].minimum_partition_bytes] | add' "$manifest")"
target_bytes=$(( (target_gib << 30) - staging_bytes - (1 << 30) ))
[ "$target_bytes" -ge $((16 << 30)) ] \
  || die "a ${target_gib} GiB disk leaves $target_bytes bytes beside the ${staging_bytes}-byte staging"

mkdir -p "$storage/ssh"
chmod 0700 "$storage/ssh"
rm -f "$server_ssh_key" "$server_ssh_key.pub"
ssh-keygen -q -t ed25519 -N '' -C "tilo-server-plan-$TILO_VM_CYCLE" -f "$server_ssh_key"
# The cycle's own key is not in the cached image: this seed's new instance-id
# makes cloud-init run once more on the prepared machine and add it. The seed
# is also the only boot that carries a NoCloud datasource.
seed="$cycle_dir/seed"
mkdir -p "$seed"
cat > "$seed/user-data" <<EOF
#cloud-config
growpart: {mode: 'off'}
resize_rootfs: false
ssh_pwauth: false
users:
  - name: cycle
    shell: /bin/bash
    lock_passwd: true
    sudo: 'ALL=(ALL) NOPASSWD:ALL'
    ssh_authorized_keys: ['$(cat "$server_ssh_key.pub")']
EOF
printf 'instance-id: tilo-server-plan-%s\nlocal-hostname: retained-fedora\n' "$TILO_VM_CYCLE" > "$seed/meta-data"
truncate -s 8M "$cycle_dir/seed.raw"
mkfs.vfat -n CIDATA "$cycle_dir/seed.raw" >/dev/null
mcopy -i "$cycle_dir/seed.raw" "$seed/user-data" "$seed/meta-data" ::/

# What the person would have downloaded onto the machine: the Imager, the
# bundle, the plan and its token, as one tar the machine reads off a disk of
# its own. Over the user-mode network, scp moved them at a few MB/s. The tar
# is attached raw, so the bytes are written once rather than through a qcow2
# copy of the same archive.
transfer="$cycle_dir/transfer"
rm -rf "$transfer"
mkdir -p "$transfer/bundle"
ln -s "$(realpath "$imager")" "$transfer/imager"
for file in "$manifest" "$esp_image" "$root_image"; do
  ln -s "$(realpath "$file")" "$transfer/bundle/$(basename "$file")"
done
ln -s "$storage/plan.json" "$transfer/plan.json"
ln -s "$storage/machine.token" "$transfer/machine.token"
if [ -n "$development_layers" ]; then
  [ -d "$development_layers" ] \
    || die "--development-layers must name a directory: $development_layers"
  mkdir -p "$transfer/development-layers"
  for layer in "$development_layers"/*; do
    [ -f "$layer" ] && [ ! -L "$layer" ] || continue
    ln -s "$(realpath "$layer")" "$transfer/development-layers/$(basename "$layer")"
  done
  layers_copied=$(ls -A "$transfer/development-layers" | wc -l)
  [ "$layers_copied" -gt 0 ] \
    || die "--development-layers holds no regular files: $development_layers"
fi
if [ -n "$medium_layers" ]; then
  [ -d "$medium_layers" ] \
    || die "--medium-layers must name a directory: $medium_layers"
  mkdir -p "$transfer/medium-layers"
  for layer in "$medium_layers"/*; do
    [ -f "$layer" ] && [ ! -L "$layer" ] || continue
    ln -s "$(realpath "$layer")" "$transfer/medium-layers/$(basename "$layer")"
  done
  medium_layers_copied=$(ls -A "$transfer/medium-layers" | wc -l)
  [ "$medium_layers_copied" -gt 0 ] \
    || die "--medium-layers holds no regular files: $medium_layers"
fi
tar -C "$transfer" --dereference --sparse --owner=0 --group=0 -cf "$cycle_dir/transfer.tar" .
rm -rf -- "$transfer"

server_vm boot \
  --disk "$retained" --serial tilo-retained-disk --attach "$target_disk" \
  --attach "$cycle_dir/transfer.tar,format=raw" --attach "$cycle_dir/seed.raw" --2d --no-tpm \
  || die 'the retained Fedora did not start'
wait_server_ssh 240 || {
  server_vm status >&2 2>&1 || true
  serial_tail server "$server_dir"
  die 'the retained Fedora did not accept SSH'
}
server 'test -e /var/lib/tilo-cycle-root-grown' || die 'the prepared retained Fedora does not carry the grown root marker'
# podman runs the privileged staging container; efibootmgr reads back the boot
# entry it writes. Both are in the prepared image, so a missing one is a broken
# image and not something the cycle installs around.
server 'command -v podman >/dev/null && command -v efibootmgr >/dev/null' \
  || die 'the prepared retained Fedora has no podman and efibootmgr for the staging'
# A disk nobody has partitioned yet carries no table at all, which `sfdisk
# --json` answers as an error rather than an empty list: `lsblk` reads the
# device either way.
server "sudo lsblk -J -b -o NAME,TYPE,PARTN /dev/vdb" > "$evidence/04-target-empty.json" \
  || die 'the target disk cannot be read'
python3 - "$evidence/04-target-empty.json" <<'PY' || die 'the target disk is not empty'
import json, sys
rows = json.load(open(sys.argv[1]))['blockdevices']
assert len(rows) == 1 and rows[0]['type'] == 'disk', rows
assert not rows[0].get('children'), rows
PY
# Staging writes where a disk's partition table says nothing is used yet, so a
# disk the person has not prepared takes the empty GPT their other disks carry
# before the request names it.
printf 'label: gpt\n' | server "sudo sfdisk /dev/vdb" \
  > "$evidence/04-target-labelled.txt" 2>&1 \
  || die 'the target disk could not take a GPT'
note 'the retained Fedora is up and its target disk is empty'
mark_step 04-retained ok

# --- copy the imager, bundle, plan and token into the machine ----------------
phase=copy-in
need=$(( $(stat -c %s "$cycle_dir/transfer.tar") + (1 << 30) ))
avail="$(server "df -B1 --output=avail /var/tmp | tail -n 1" | tr -d ' \t\n')"
[ "$avail" -ge "$need" ] || die "the retained root has $avail bytes free, the bundle needs $need"
guest_dir=/var/tmp/tilo-server-plan
# The unpack runs as a unit of the machine's own, not under the SSH session:
# a session that ended part way through ten gigabytes (the connection closed
# by the machine) took the unpack with it.
server "install -d -m 0755 $guest_dir && sudo systemd-run --quiet --unit=tilo-cycle-copy-in \
  -p Type=oneshot -p RemainAfterExit=yes \
  bash -c 'tar -C $guest_dir --no-same-owner -xSf /dev/disk/by-id/virtio-tilo-attach-1 && chown -R cycle:cycle $guest_dir'" \
  || die 'the machine did not start unpacking the installer and its bundle'
unpacked=""
for i in $(seq 1 1800); do
  state="$(server 'systemctl is-active tilo-cycle-copy-in' 2>/dev/null || true)"
  case "$state" in
    active) unpacked=1; break ;;
    failed) break ;;
  esac
  sleep 2
done
server 'journalctl -b -u tilo-cycle-copy-in --no-pager' > "$evidence/05-copy-in.txt" 2>&1 || true
[ -n "$unpacked" ] || { tail -n 20 "$evidence/05-copy-in.txt" >&2; die "the machine could not unpack the installer and its bundle (${state:-no answer})"; }
server "chmod 0600 $guest_dir/machine.token"
layers_flag=""
if [ -n "$development_layers" ]; then
  server "chmod 0700 $guest_dir/development-layers && chmod 0600 $guest_dir/development-layers/*"
  layers_flag="--development-layers development-layers"
  note "the machine carries $layers_copied prebuilt development layer(s)"
fi
medium_flag=""
if [ -n "$medium_layers" ]; then
  server "chmod 0700 $guest_dir/medium-layers && chmod 0600 $guest_dir/medium-layers/*"
  medium_flag="--medium-layers medium-layers"
  note "the live medium carries $medium_layers_copied prebuilt layer(s) of its own"
fi
missing_libs="$(server "ldd $guest_dir/imager | grep 'not found' || true")"
[ -z "$missing_libs" ] || die "the imager cannot start on the retained Fedora: $missing_libs"
note 'the installer, its bundle, the plan and its token are on the machine'
mark_step 05-copy-in ok

# --- stage onto the second disk from a privileged container ------------------
# The request names the disk by its serial and carries the machine's plan and
# token; the helper resolves and re-probes that disk inside the container,
# where the mount table names no system disk at all.
phase=stage
server "cd $guest_dir && ./imager --tilo-staging-request --action stage \
  --disk serial:tilo-install-target \
  --manifest bundle/tilo-internal-installer-$TILO_VM_ARCH.json \
  --component staging-esp=bundle/tilo-internal-installer-$TILO_VM_ARCH-esp.img \
  --component staging-root=bundle/tilo-internal-installer-$TILO_VM_ARCH-root.img \
  --target-bytes $target_bytes \
  --plan plan.json --token-file machine.token \
  $layers_flag $medium_flag \
  --out 06-request.json" > "$evidence/06-request-summary.json" 2>&1 \
  || { cat "$evidence/06-request-summary.json" >&2; die 'the staging request was refused'; }
server "sudo install -d -m 0700 /var/lib/tilo-imager"
# The request names the bundle, the plan and the token by the absolute paths
# the guest knows, so the container mounts that tree at the same path. The
# helper trusts files of root or of the person sudo ran it for (SUDO_UID), as
# `sudo imager --tilo-staging-helper` does; sudo's variable is handed into the
# container, which starts with an environment of its own. The helper reads and
# writes the partition table with util-linux's lsblk, sfdisk and partx, which
# Fedora's container image leaves out.
server "sudo podman run --rm --privileged --pid=host --security-opt label=disable \
  -e SUDO_UID \
  -v /dev:/dev -v /sys:/sys \
  -v /sys/firmware/efi/efivars:/sys/firmware/efi/efivars \
  -v $guest_dir:$guest_dir:z -v /var/lib/tilo-imager:/var/lib/tilo-imager:z \
  registry.fedoraproject.org/fedora:44 bash -c '\
    dnf install -y -q --setopt=install_weak_deps=False util-linux >/dev/null \
    && exec $guest_dir/imager --tilo-staging-helper $guest_dir/06-request.json $guest_dir/06-progress.jsonl'" \
  > "$evidence/06-progress.stdout" 2> "$evidence/06-progress.stderr" \
  || { tail -n 60 "$evidence/06-progress.stderr" >&2; die 'the staging helper failed in its container'; }
server "cat $guest_dir/06-progress.jsonl" > "$evidence/06-progress.jsonl" || true
python3 - "$evidence/06-progress.jsonl" <<'PY' || die 'the staging helper did not finish ok'
import json, sys
lines = [line for line in open(sys.argv[1], encoding='utf-8').read().splitlines() if line.strip()]
last = json.loads(lines[-1]) if lines else {}
assert last.get('ok') is True, last
PY
server "sudo efibootmgr -v" > "$evidence/06-efibootmgr.txt"
grep -q 'Tilo installer' "$evidence/06-efibootmgr.txt" || die 'the staging wrote no Tilo installer boot entry'
grep -q 'BootNext: [0-9A-Fa-f]\{4\}' "$evidence/06-efibootmgr.txt" || die 'the staging wrote no BootNext'
server "sudo sfdisk --json /dev/vdb" > "$evidence/06-target-disks.json"
jq -e '.partitiontable.partitions | length == 2' "$evidence/06-target-disks.json" >/dev/null \
  || die 'the target disk does not carry exactly the two staging partitions'
note 'the machine is staged to boot its installer'
mark_step 06-staged ok

# --- reboot through BootNext; the installer installs with nobody there -------
phase=installer
# The reboot is asked of the machine's own systemd a moment from now, so the
# request answers before the machine goes down; it is asked again until it is
# taken, since the SSH that carries it may time out on a loaded machine. The
# firmware then loads the installer's entry through BootNext, which the
# serial shows.
rebooting=""
for attempt in $(seq 1 10); do
  if server 'sudo systemd-run --quiet --on-active=3 --unit=tilo-cycle-reboot systemctl reboot' \
      >> "$evidence/07-reboot.txt" 2>&1; then
    rebooting=1
    break
  fi
  sleep 3
done
[ -n "$rebooting" ] || { cat "$evidence/07-reboot.txt" >&2; die 'the machine did not take the reboot into its installer'; }
for i in $(seq 1 300); do
  tr -d '\000' < "$server_dir/serial.log" 2>/dev/null | grep -q 'Boot0100 "Tilo installer"' && break
  [ "$i" -lt 300 ] || {
    tr -d '\000' < "$server_dir/serial.log" | tail -n 40 >&2 || true
    die 'the firmware did not load the Tilo installer through BootNext'
  }
  sleep 1
done
note 'the machine boots its installer'
# The machine's asks reach the owner's devices over the peer network. The
# install, its join and the unlock keyslot are one pass; each ask waits as an
# asked record, which the person answers with its `resolve`.
# An installer that stopped on its own error never asks: whether its console channel says one
# (status 0), says none (1), or no longer answers (2), as once the installed system booted.
installer_stopped() {
  local said rc=0
  said="$(python3 "$dev_dir/installer-console.py" --socket "$(server_vm console)" state 2>/dev/null)" \
    || rc=$?
  [ "$rc" -eq 0 ] || return 2
  jq -e '.unattended.error // empty' >/dev/null <<<"$said"
}
# What the installer says of itself when an ask never came: its own answer on its console channel
# (the step it stands on and what that step says, or why it did not answer) and its journal.
# It redacts its recovery key itself; an answer that still shows one is never kept.
installer_said() {
  local label=$1 state="$out/server-installer-state-$1.json"
  python3 "$dev_dir/installer-console.py" --socket "$(server_vm console)" state --save "$state" \
    >/dev/null 2>"$state.err" && rm -f "$state.err" || mv -f "$state.err" "$state"
  ! grep -aEqi '::tilo-recovery-key::|[bcdfghjkmnpqrstvwxyz]{8}(-[bcdfghjkmnpqrstvwxyz]{8}){7}' \
    "$state" || : > "$state"
  cat "$state" >&2
  installer_diagnosis "$label"
}
# The machine's boot asks one of the owner's devices to release its unlock half
# (`tilo.device#releaseHalf`) in an asked record: its invocation and the workspace it waits in,
# once it waits. The device keeps that record in the person's own workspace, which is not the
# one the owner's session has open, so each workspace of theirs is read by its id, as the
# certify ask is. The listings are kept as evidence of what asked.
await_owner_unlock_ask() {
  local label=$1 listed="$out/owner-unlock-$1" found="" installer=1 rc workspace
  local deadline=$((SECONDS + ${TILO_SERVER_CYCLE_ASK_SECONDS:-1200}))
  while [ "$SECONDS" -lt "$deadline" ]; do
    owner_cmd tilo do 'account/workspaces#list' --json > "$listed-workspaces.json" \
      2> "$listed-workspaces.err" || true
    for workspace in $(jq -r '.result.workspaces // [] | .[].id' "$listed-workspaces.json" \
        2>/dev/null || true); do
      owner_cmd tilo invocations -w "$workspace" --limit 200 --json \
        > "$listed-$workspace.json" 2> "$listed-$workspace.err" || true
      found="$(jq -r '[.items // [] | .[]
          | select(.status == "waiting")
          | select((.asked.action // .action // "") | endswith("#releaseHalf"))][0]
          | select(.) | "\(.id) \(.asked.workspace // "'"$workspace"'")"' "$listed-$workspace.json" 2>/dev/null || true)"
      [ -z "$found" ] || { printf '%s\n' "$found"; return 0; }
    done
    # Before the first boot, the installer still finishing the install may stop on its own error.
    if [ -n "$installer" ]; then
      rc=0; installer_stopped || rc=$?
      [ "$rc" -ne 0 ] || break
      [ "$rc" -ne 2 ] || installer=""
    fi
    sleep 1
  done
  [ ! -f "$server_dir/serial.log" ] \
    || tr -d '\000' < "$server_dir/serial.log" | grep -viE 'recovery[ _-]?key' | tail -n 60 >&2 || true
  # The installer says what it is doing on its screen and in its journal,
  # never on the serial: the screen is what a person at the machine would see.
  local shot
  shot="$(server_vm shot "unasked-$label" 2>/dev/null)" && cp -f "$shot" "$out/server-screen-$label.png" || true
  # Its installer, while that still answers, says what stopped it.
  [ -z "$installer" ] || installer_said "$label"
  die "the owner was never asked to release the boot's half ($label)"
}
# The machine's daemon has the person's root certify its boot key, so the owner's device asks the
# person (`devices#certifyKey`) in an asked record: its invocation and the workspace it waits in,
# once it waits. The person has more than one workspace and the owner logged in to no server, so
# each workspace of theirs is read by its id. The listings, and what refused them, are kept as
# evidence of what asked.
# What a live installer that never enrolled says about itself: its recovery console's root shell
# (tty2, choice 5) writes the installer's runtime files with their labels, the window's process
# context, the live module list, its setup units, the boot's AVCs, what the install said and what
# this machine's daemon said to the serial line, each line marked, and only the marked lines are
# kept. No secret is in any of them.
installer_diagnosis() {
  local label=$1 serial="$server_dir/serial.log"
  [ -f "$serial" ] || return 0
  server_vm keys ctrl-alt-f2 >/dev/null 2>&1 || return 0
  sleep 3
  server_vm type 5 >/dev/null 2>&1 && server_vm keys ret >/dev/null 2>&1 || return 0
  sleep 3
  server_vm type "(id greetd; ls -laZ /run/tilo-installer; ps -eZ | grep -E 'installer|cage'; semodule -l | grep tilo; systemctl --no-pager status tilo-installer-setup tilo-staging-handoff; ls -l /usr/share/tilo/unverified-vm-install /dev/virtio-ports/; cat /usr/lib/tilo/image-role /usr/lib/tilo/image-build; systemd-detect-virt; ausearch -m avc,user_avc -ts boot; systemctl --no-pager status 'tilo-install-*'; journalctl -b --no-pager -g 'avc|staging-handoff' | tail -n 30; journalctl -b --no-pager -t tilo-install -t tilo-installer | tail -n 60; journalctl -b --no-pager -u tilo-runtime -p warning | grep -vE 'moq_net|not indexed|reads none of it' | tail -n 60) 2>&1 | sed 's/.*/TILO-DIAG: &/' > /dev/ttyS0" \
    >/dev/null 2>&1 && server_vm keys ret >/dev/null 2>&1 || return 0
  sleep 15
  tr -d '\000' < "$serial" | grep -a 'TILO-DIAG: ' > "$out/installer-diagnosis-$label.txt" || true
  cat "$out/installer-diagnosis-$label.txt" >&2
}
await_owner_certify_ask() {
  local label=$1 listed="$out/owner-asked-$1" found="" workspace
  local deadline=$((SECONDS + ${TILO_SERVER_CYCLE_ASK_SECONDS:-1200}))
  while [ "$SECONDS" -lt "$deadline" ]; do
    owner_cmd tilo do 'account/workspaces#list' --json > "$listed-workspaces.json" \
      2> "$listed-workspaces.err" || true
    for workspace in $(jq -r '.result.workspaces // [] | .[].id' "$listed-workspaces.json" \
        2>/dev/null || true); do
      owner_cmd tilo invocations -w "$workspace" --limit 200 --json \
        > "$listed-$workspace.json" 2> "$listed-$workspace.err" || true
      found="$(jq -r '[.items // [] | .[]
          | select(.status == "waiting")
          | select((.asked.action // .action // "") | endswith("#certifyKey"))
          | select((.asked.workspace // "") != "")][0]
          | select(.) | "\(.id) \(.asked.workspace)"' "$listed-$workspace.json" 2>/dev/null || true)"
      [ -z "$found" ] || { printf '%s\n' "$found"; return 0; }
    done
    installer_stopped && break
    sleep 1
  done
  cat "$listed"-*.err >&2 2>/dev/null || true
  [ ! -f "$server_dir/serial.log" ] \
    || tr -d '\000' < "$server_dir/serial.log" | grep -viE 'recovery[ _-]?key' | tail -n 60 >&2 || true
  # The installer's second stage says what it is doing on its screen, never on the serial.
  local shot
  shot="$(server_vm shot "unasked-$label" 2>/dev/null)" && cp -f "$shot" "$out/server-screen-$label.png" || true
  installer_said "$label"
  die "the owner was never asked to certify the machine's boot key ($label)"
}
# The person answers the asked record `invocation` in `workspace` where Tilo asks them: on their
# shell's screen, whose question card offers "Don't allow" and a yes named for what it asks
# ("Certify a key"). Only the shell's own press is the person's answer; a program of theirs,
# `tilo do` among them, is refused one. The card's two answers are the screen's targets whose
# identity is the invocation's resolve; what the screen showed is kept as evidence, and the answer
# is done once the record stops waiting.
answer_owner() {
  local verdict=$1 invocation=$2 workspace=$3 i press="" status=""
  for i in $(seq 1 60); do
    owner_control raw '{"op":"list_targets","doing":"resolve"}' \
      > "$out/owner-ask-$invocation.json" 2>&1 || true
    press="$(jq -r --arg id "$invocation" --arg verdict "$verdict" '[.targets // [] | .[]
        | select(.identity | startswith($id))
        | select((.name == "Don'"'"'t allow") == ($verdict != "allow"))][0].name // empty' \
      "$out/owner-ask-$invocation.json" 2>/dev/null || true)"
    [ -z "$press" ] || break
    sleep 1
  done
  [ -n "$press" ] || { cat "$out/owner-ask-$invocation.json" >&2
    die "the owner's screen never showed the question $invocation to answer ($verdict)"; }
  owner_control click "$press" > "$out/owner-answer-$invocation.txt" 2>&1 \
    || { cat "$out/owner-answer-$invocation.txt" >&2
         die "the owner's screen did not take \"$press\" for $invocation"; }
  # Answered, the question leaves the screen, and its record waits no more or leaves the
  # workspace's listing with the call it asked about.
  for i in $(seq 1 60); do
    owner_control raw '{"op":"list_targets","doing":"resolve"}' \
      > "$out/owner-asked-after-$invocation.json" 2>/dev/null || true
    if jq -e --arg id "$invocation" \
        '(.targets | type) == "array" and (any(.targets[]; .identity | startswith($id)) | not)' \
        "$out/owner-asked-after-$invocation.json" >/dev/null 2>&1; then
      status="$(owner_cmd tilo invocations -w "$workspace" --limit 200 --json 2>/dev/null \
        | jq -r --arg id "$invocation" '.items // [] | .[] | select(.id == $id) | .status' \
          2>/dev/null || true)"
      [ "$status" != waiting ] && return 0
    fi
    sleep 1
  done
  # What the press answered, what the screen still offered, and what the record said last.
  cat "$out/owner-answer-$invocation.txt" "$out/owner-asked-after-$invocation.json" >&2 || true
  printf 'its record: %s\n' "${status:-still on the screen}" >&2
  die "the owner pressed \"$press\" for $invocation, and it still waits on their screen"
}
# The machine joins the owner's devices with the ticket the plan staged, which
# the owner's daemon serves: the person approved it when they planned the
# machine, so nobody is asked. Only a machine that joined can ask for the
# unlock keyslot, so that question is the join's proof.
# The wait's own failure ends the cycle here: a here-string would hand `read` an empty line.
certify_ask="$(await_owner_certify_ask sibling)"
read -r certify_invocation certify_workspace <<<"$certify_ask"
mark_step 07-joined ok
note "the owner approves the machine's unlock keyslot: $certify_invocation"
answer_owner allow "$certify_invocation" "$certify_workspace"
mark_step 08-sibling ok

phase=first-boot
# The wait's own failure ends the cycle here: a here-string would hand `read` an empty line.
unlock_ask="$(await_owner_unlock_ask first-boot)"
read -r unlock_invocation unlock_workspace <<<"$unlock_ask"
note "the owner releases the first boot's half: $unlock_invocation"
answer_owner allow "$unlock_invocation" "$unlock_workspace"
mark_step 09-first-unlock ok

# What the owner's device knows of the machine: its name, its device key and
# the recovery key the install handed over with the enrolment.
await_server_status() {
  local before_opened=${1:-} output="" opened
  local deadline=$((SECONDS + ${TILO_SERVER_CYCLE_STATUS_SECONDS:-600}))
  while [ "$SECONDS" -lt "$deadline" ]; do
    output="$(owner_cmd tilo server status "$server_name" 2>&1 || true)"
    printf '%s\n' "$output" > "$out/server-status-latest.txt"
    opened="$(sed -n 's/^  opened: *//p' <<<"$output" | head -n 1)"
    if printf '%s\n' "$output" | grep -q 'opened:' \
      && printf '%s\n' "$output" | grep -q 'by you, on one of your devices' \
      && [ -n "$opened" ] \
      && { [ -z "$before_opened" ] || [ "$opened" != "$before_opened" ]; }; then
      printf '%s\n' "$output" > "$evidence/${2:-09-status}.txt"
      return 0
    fi
    sleep 1
  done
  printf '%s\n' "$output" >&2
  # What the owner's device knows of its servers, and what the machine itself last said.
  owner_cmd tilo server list 2>&1 | tee "$out/server-list-${2:-09-status}.txt" >&2 || true
  # Where the plan stands: a server is listed only once its plan finished, so this names the
  # step the machine still waits at.
  owner_cmd tilo machine show "$plan_id" 2>&1 | tee "$out/machine-show-${2:-09-status}.txt" >&2 || true
  if [ -f "$server_dir/serial.log" ]; then
    # What the machine itself said of its plan and its servers' document, kept with the evidence:
    # whether the plan reached it, what it waits on, and why it did not finish. Its last lines
    # follow, as they are.
    tr -d '\000' < "$server_dir/serial.log" | grep -viE 'recovery[ _-]?key' \
      | grep -E 'device::keep|plan|install|configuration|ERROR' | grep -v 'device::packages' \
      | tail -n 80 | tee "$evidence/server-plan-${2:-09-status}.txt" >&2 || true
    tr -d '\000' < "$server_dir/serial.log" | grep -viE 'recovery[ _-]?key' | tail -n 40 >&2 || true
  fi
  return 1
}
await_server_status '' 09-status || die 'the installed machine never came up unlocked'
note 'the installed machine is up and opened by its owner'
mark_step 09-first-boot ok

# --- the machine holds the workspace its plan named --------------------------
phase=holding
# The owner's device, which hosts the workspace, names the machine a store of it once it
# enrolled; the machine says so in its own status once its copy is current.
held=""
hold_deadline=$((SECONDS + ${TILO_SERVER_CYCLE_HOLD_SECONDS:-600}))
while [ "$SECONDS" -lt "$hold_deadline" ]; do
  owner_cmd tilo server status "$server_name" --json > "$out/server-holding-latest.json" 2>&1 || true
  held="$(jq -c --arg ws "$held_workspace" '[.. | objects | select(has("holding"))][0].holding // []
      | map(select(.workspace == $ws))[0]
      | select(. and (.holders | any(.role == "store" and .current)))' \
    "$out/server-holding-latest.json" 2>/dev/null || true)"
  [ -z "$held" ] || break
  sleep 1
done
[ -n "$held" ] || {
  cat "$out/server-holding-latest.json" >&2
  # Where the plan's hosting stands: whether the owner's device named the machine a holder.
  owner_cmd tilo machine show "$plan_id" >&2 2>&1 || true
  die 'the machine never held the workspace its plan named'
}
printf '%s\n' "$held" > "$evidence/09-holding.json"
note "the machine holds the owner's workspace $held_workspace as a store"
mark_step 09-holding ok

# --- Tilo becomes the default start, and a restart opens unattended ----------
phase=default-start
# The boot notes when it opened; the next boot's note names another moment,
# whatever time each took to reach the point where it answers.
first_opened="$(sed -n 's/^  opened: *//p' "$evidence/09-status.txt" | head -n 1)"
[ -n "$first_opened" ] || die 'the first status named no unlocked boot to tell the restart by'
owner_cmd tilo server set-default-start "$server_name" \
  > "$evidence/10-default-start.txt" 2>&1 \
  || { cat "$evidence/10-default-start.txt" >&2; die 'the machine did not take Tilo as its default start'; }
owner_cmd tilo server reboot "$server_name" > "$evidence/10-reboot.txt" 2>&1 \
  || { cat "$evidence/10-reboot.txt" >&2; die 'the machine did not take a restart'; }
phase=restart
# The wait's own failure ends the cycle here: a here-string would hand `read` an empty line.
second_ask="$(await_owner_unlock_ask restart)"
read -r second_invocation second_workspace <<<"$second_ask"
note "the owner releases the restarted boot's half: $second_invocation"
answer_owner allow "$second_invocation" "$second_workspace"
await_server_status "$first_opened" 11-status || die 'the machine did not come up unlocked after the restart'
note 'the restarted machine is up and opened by its owner again'
mark_step 11-restart ok

# --- the recovery key is on the person's devices -----------------------------
phase=recovery-key
# The key itself is a secret: it is read outside the artifact directory and
# never copied into it, as the installer's serial is withheld for the same
# reason.
owner_cmd tilo server recovery-key "$server_name" --json \
  > "$storage/recovery-key.json" 2> "$evidence/12-recovery-key.stderr" \
  || { cat "$evidence/12-recovery-key.stderr" >&2; die 'the owner device kept no recovery key'; }
jq -e '.key | length > 16' "$storage/recovery-key.json" >/dev/null \
  || die 'the recovery key the owner device kept is empty'
jq -e '.label == $name' --arg name "$server_name" "$storage/recovery-key.json" >/dev/null \
  || die 'the saved recovery key names another machine'
jq '{machine, label, key_chars: (.key | length)}' "$storage/recovery-key.json" \
  > "$evidence/12-recovery-key.json"
note 'the owner device holds the recovery key'
mark_step 12-recovery-key ok

phase=done
printf 'PASS\n' > "$out/verdict.txt"
note 'the planned server installed unattended and opened with its owner on every boot'
