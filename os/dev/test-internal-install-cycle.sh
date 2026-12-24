#!/usr/bin/env bash
# USB-free installation round trip on one OVMF guest (design spec §9).
#
#   ./os/dev/test-internal-install-cycle.sh --fedora-sha256 SHA256 \
#       (--fedora-image PATH | --fedora-url URL | --prepared-dir DIR) \
#       (--bundle-dir EXPORT_DIR | --installer-disk DISK) [--imager PATH] \
#       [--release-tag imager-vX.Y.Z] [--scenario NAME] [--graphics gl|software] \
#       [--install-proof | --require-guided] [--out DIRECTORY]
#
# One virtual disk carries a real retained Fedora (Fedora Cloud Base, UEFI,
# pinned by SHA-256) followed by >=120 GiB of unallocated space. The retained
# system runs the real `imager --tilo-staging-request` (unprivileged) and
# `sudo imager --tilo-staging-helper`, reboots, and the firmware's one-shot
# BootNext starts the staged live installer from that same disk. The installer
# is driven through its published actions and checked on screen, like
# os/dev/test-installer-cycle.sh. The installed Tilo then boots (BootNext
# set by the installer), completes its first login, and reclaims the staging
# partitions; a cold boot without BootNext must start the retained
# Fedora with its firmware order, ESP loaders and partitions intact. Boot the
# new Tilo entry again to verify that the unlocked filesystem grew too.
#
# Scenarios (--scenario):
#   round-trip        (default) the complete flow above
#   interrupt-resume  kill -9 the helper during write-root, rerun the same
#                     request, require it to resume to a valid staged state
#   remove            stage, then `remove`: partitions, owned entry and
#                     BootNext gone, BootOrder unchanged
#   boot-next-busy    a foreign BootNext set before staging must be refused
#                     with `boot-next-busy` and nothing mutated
#
# Inputs:
#   --bundle-dir     output of os/dev/export-internal-bundle.sh (exported with
#                    RELEASE_ID == --release-tag); or
#   --installer-disk a built live installer disk (qcow2 or raw), exported here
#                    (needs `sudo -n`)
#   --imager         a test imager built by os/dev/build-internal-cycle-imager.sh
#                    for exactly this bundle; built here when omitted
#
# Evidence: every step writes machine-readable JSON under OUT/evidence/
# (partition table, firmware variables decoded from efivarfs bytes, ESP loader
# digests, machine-id, helper progress and outcomes, comparison verdicts) and
# appends to OUT/evidence/steps.jsonl. A missing prerequisite fails the run.
set -euo pipefail

dev_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$dev_dir/../.." && pwd)"
vm="$dev_dir/vm.sh"
evidence_py="$dev_dir/internal_cycle_evidence.py"

die() { printf 'internal install cycle: %s\n' "$*" >&2; exit 1; }
usage() { sed -n '2,43p' "$0" >&2; exit 2; }

prepared="" fedora_image="" fedora_url="" fedora_sha256="" bundle_dir="" installer_disk="" imager=""
release_tag="${TILO_INTERNAL_CYCLE_RELEASE_TAG:-imager-v0.0.0}"
scenario=round-trip graphics=gl out=""
proof=()
require_guided=0
while [ "$#" -gt 0 ]; do
  case "$1" in
    --prepared-dir) prepared="${2:-}"; shift 2 ;;
    --fedora-image) fedora_image="${2:-}"; shift 2 ;;
    --fedora-url) fedora_url="${2:-}"; shift 2 ;;
    --fedora-sha256) fedora_sha256="${2:-}"; shift 2 ;;
    --bundle-dir) bundle_dir="${2:-}"; shift 2 ;;
    --installer-disk) installer_disk="${2:-}"; shift 2 ;;
    --imager) imager="${2:-}"; shift 2 ;;
    --release-tag) release_tag="${2:-}"; shift 2 ;;
    --scenario) scenario="${2:-}"; shift 2 ;;
    --install-proof) proof=(--install-proof); shift ;;
    --require-guided) require_guided=1; shift ;;
    --graphics) graphics="${2:-}"; shift 2 ;;
    --out) out="${2:-}"; shift 2 ;;
    -h|--help) usage ;;
    *) printf 'unknown option: %s\n' "$1" >&2; usage ;;
  esac
done
(( !require_guided || ${#proof[@]} == 0 )) || die "the packaged installer cannot use a development proof port"
case "$scenario" in round-trip|interrupt-resume|remove|boot-next-busy) ;; *) die "unknown scenario: $scenario" ;; esac
case "$graphics" in gl) display_arg=--gl ;; software) display_arg=--2d ;; *) die "graphics must be gl or software" ;; esac
[[ "$fedora_sha256" =~ ^[0-9a-f]{64}$ ]] || die "--fedora-sha256 must pin the Fedora Cloud Base image"
if [[ -n $prepared ]]; then
  [[ -z $fedora_image$fedora_url ]] || die "a prepared disk cannot be combined with a raw Fedora input"
else
  [ -n "$fedora_image$fedora_url" ] && [ -z "$fedora_image" -o -z "$fedora_url" ] \
    || die "pass exactly one of --fedora-image or --fedora-url"
fi
[ -n "$bundle_dir$installer_disk" ] && [ -z "$bundle_dir" -o -z "$installer_disk" ] \
  || die "pass exactly one of --bundle-dir or --installer-disk"
[[ "$release_tag" =~ ^imager-v[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "--release-tag must be imager-vMAJOR.MINOR.PATCH"

export TILO_VM_ARCH="${TILO_VM_ARCH:-$(uname -m)}"
case "$TILO_VM_ARCH" in
  x86_64|aarch64) ;;
  *) die "unsupported guest architecture: $TILO_VM_ARCH" ;;
esac

# --- prerequisites: fail, never skip -------------------------------------------
required=(qemu-img sfdisk mkfs.vfat mcopy ssh ssh-keygen scp python3 sha256sum truncate socat jq)
[ "$scenario" != round-trip ] || required+=(tesseract)
[ -z "$fedora_url" ] || required+=(curl)
for tool in "${required[@]}"; do
  command -v "$tool" >/dev/null 2>&1 || die "missing required tool: $tool"
done
if [ "${TILO_ACCEL:-auto}" != tcg ]; then
  [ -c /dev/kvm ] && [ -r /dev/kvm ] && [ -w /dev/kvm ] \
    || die "/dev/kvm is not usable (set TILO_ACCEL=tcg only for a deliberately slow diagnostic run)"
fi

out="${out:-$PWD/internal-install-cycle-artifacts}"
mkdir -p "$out"
out="$(cd "$out" && pwd)"
export TILO_VM_CYCLE="${TILO_VM_CYCLE:-internal-install-cycle-$$}"
storage="${TILO_INTERNAL_CYCLE_STORAGE:-$(dirname "$out")/.$(basename "$out")-storage-$TILO_VM_CYCLE}"
run="${TILO_RUN:-${XDG_RUNTIME_DIR:-/tmp}/tilo-vm-$TILO_VM_CYCLE}"
cycle_dir="$storage/vm-cycles/$TILO_VM_CYCLE"
evidence="$out/evidence"
mkdir -p "$out" "$storage" "$evidence"
export TILO_INSTALLER_OUTPUT="$storage"
export TILO_RUN="$run"
export TILO_MEM="${TILO_MEM:-8192}"
export TILO_SSH_PORT="${TILO_SSH_PORT:-2222}"
export TILO_BOOT_WAIT_SECS="${TILO_BOOT_WAIT_SECS:-1800}"
# The disk passphrase and account password of the installed Tilo (a
# disposable test target; the same convention as test-installer-cycle.sh).
export TILO_USER="${TILO_INTERNAL_CYCLE_USER:-cycleuser}"
export TILO_PASS="${TILO_INTERNAL_CYCLE_PASSPHRASE:-cycle-passphrase-2026}"
free_gib="${TILO_INTERNAL_CYCLE_FREE_GIB:-128}"
root_growth_gib="${TILO_INTERNAL_CYCLE_ROOT_GROWTH_GIB:-40}"
target_bytes=$((64 << 30))
[ "$free_gib" -ge 120 ] || die "at least 120 GiB of unallocated space must follow the retained root"
retained="$cycle_dir/retained.qcow2"
# virtio disks expose no WWN; the installer and its backend require a stable
# hardware identity, so every boot gives the one disk the same serial.
disk_serial=tilo-retained-disk
guest_dir=/var/tmp/tilo-cycle

# shellcheck source=os/dev/installer-cycle-lib.sh
source "$dev_dir/installer-cycle-lib.sh"

# --- evidence ------------------------------------------------------------------
phase=setup
record_step() {
  python3 - "$evidence/steps.jsonl" "$1" "$2" "${3:-}" <<'PY'
import json, sys, time
path, step, status, artifact = sys.argv[1:]
with open(path, 'a', encoding='utf-8') as handle:
    handle.write(json.dumps({'step': step, 'status': status, 'artifact': artifact or None,
                             'at': int(time.time())}, sort_keys=True) + '\n')
PY
}
json_field() { python3 -c 'import json,sys; v=json.load(open(sys.argv[1]))
for k in sys.argv[2].split("."): v=v[k]
print(v)' "$1" "$2"; }

copy_serial() {
  local label="$1"
  if [[ ${queried_session:-no} == yes || $label == authenticated || $label == done ]]; then
    # The login and sudo conversation stays in the disposable VM directory.
    return
  elif [ "$label" = installer ]; then
    # The live installer's stdout contains the one-time recovery key.
    printf 'withheld: live-installer serial may contain the one-time recovery key\n' \
      > "$out/installer-serial-withheld.txt"
  elif [ -f "$run/serial.log" ]; then
    tr -d '\000' < "$run/serial.log" > "$out/$label-serial.log"
  fi
  [ ! -f "$run/qemu.log" ] || cp -f "$run/qemu.log" "$out/$label-qemu.log"
}

cleanup() {
  local rc=$?
  trap - EXIT
  rm -f -- "$run/private-observe.png" "$run/private-observe.ppm"
  copy_serial "$phase" || true
  "$vm" stop >/dev/null 2>&1 || true
  printf '{"scenario":"%s","exit_status":%d,"phase":"%s"}\n' "$scenario" "$rc" "$phase" > "$evidence/verdict.json"
  scrub_artifact_secrets || rc=1
  printf '%s\n' "$rc" > "$out/exit-status.txt"
  exit "$rc"
}
prove_secret_scrubber
trap cleanup EXIT

# --- guest access (per-run key; never in the artifact directory) ---------------
key="$storage/ssh/id_ed25519"
guest() {
  ssh -i "$key" -p "$TILO_SSH_PORT" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
    -o ConnectTimeout=5 -o LogLevel=ERROR -o BatchMode=yes cycle@127.0.0.1 "$@"
}
guest_copy() {
  scp -q -i "$key" -P "$TILO_SSH_PORT" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
    -o LogLevel=ERROR -o BatchMode=yes "$1" "cycle@127.0.0.1:$2"
}
wait_ssh() {
  local attempts="${1:-180}" i
  for i in $(seq 1 "$attempts"); do
    guest true >/dev/null 2>&1 && return 0
    "$vm" status | grep -q '^running' || return 1
    sleep 5
  done
  return 1
}
wait_stopped() {
  local seconds="$1" i
  for i in $(seq 1 "$seconds"); do
    "$vm" status | grep -q '^stopped' && return 0
    sleep 1
  done
  return 1
}
collect() {
  local name="$1"
  guest "sudo python3 $guest_dir/internal_cycle_evidence.py collect" > "$evidence/$name.json" \
    || die "could not collect evidence $name"
  record_step "$name" collected "evidence/$name.json"
}
check() {
  local name="$1"; shift
  if python3 "$evidence_py" "$@" > "$evidence/$name.json"; then
    record_step "$name" pass "evidence/$name.json"
  else
    record_step "$name" fail "evidence/$name.json"
    cat "$evidence/$name.json" >&2
    die "evidence check $name failed"
  fi
}
helper_outcome() {
  python3 - "$1" <<'PY'
import json, sys
lines = [line for line in open(sys.argv[1], encoding='utf-8').read().splitlines() if line.strip()]
last = json.loads(lines[-1]) if lines else {}
print('ok' if last.get('ok') is True else 'refused:%s' % last.get('code') if 'ok' in last else 'none')
PY
}

# --- 1. inputs: bundle and a test imager that knows it ---------------------------
cycle_step verify-inputs
phase=inputs
"$vm" init-cycle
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
[[ "$imager" = /* ]] && [ -f "$imager" ] && [ -x "$imager" ] || die "--imager must be an absolute executable"
grep -aFq "$manifest_sha256" "$imager" \
  || die "the imager's compiled-in catalog does not name this bundle (build it with os/dev/build-internal-cycle-imager.sh)"
jq -n --arg arch "$TILO_VM_ARCH" --arg tag "$release_tag" --arg manifest "$manifest_sha256" \
  --arg imager "$(sha256sum "$imager" | awk '{print $1}')" --arg fedora "$fedora_sha256" \
  --arg scenario "$scenario" --argjson target "$target_bytes" --argjson free "$free_gib" \
  '{architecture:$arch,release_tag:$tag,manifest_sha256:$manifest,imager_sha256:$imager,fedora_image_sha256:$fedora,
    scenario:$scenario,target_bytes:$target,unallocated_gib:$free}' > "$evidence/01-inputs.json"
record_step 01-inputs ok evidence/01-inputs.json

# --- 2. retained Fedora disk --------------------------------------------------
phase=retained-setup
if [[ -z $prepared ]]; then
  prepared="$storage/prepared"
  if [[ -n $fedora_image ]]; then
    source_args=(--fedora-image "$fedora_image")
  else
    source_args=(--fedora-url "$fedora_url")
  fi
  TILO_RUN="$storage/prep-run" TILO_VM_CYCLE="prep-$$" \
    bash "$dev_dir/prepare-server-plan-retained.sh" "${source_args[@]}" \
      --out "$prepared" --fedora-sha256 "$fedora_sha256" --root-growth-gib "$root_growth_gib"
fi
# The preparation job verifies Fedora's digest before booting and records the
# flattened disk's own digest. Check both identities before opening a backing file.
base="$prepared/prepared.qcow2"
[[ -f $base && ! -L $base ]] || die "missing prepared Fedora disk"
jq -e --arg original "$fedora_sha256" --arg disk "$(sha256sum "$base" | awk '{print $1}')" \
  '.fedora_image_sha256 == $original and .prepared_sha256 == $disk' "$prepared/receipt.json" >/dev/null \
  || die "prepared disk or Fedora image does not match the receipt"
cp "$prepared/receipt.json" "$evidence/02-prepared.json"
bytes=$(jq -er '.virtual_size' "$prepared/receipt.json")
[[ $bytes =~ ^[0-9]+$ ]] || die "invalid retained disk size"
qemu-img create -f qcow2 -F qcow2 -b "$(realpath "$base")" "$retained" \
  "$((bytes + (free_gib << 30)))" >/dev/null

mkdir -p "$storage/ssh" "$cycle_dir/seed"
chmod 0700 "$storage/ssh"
rm -f "$key" "$key.pub"
ssh-keygen -q -t ed25519 -N '' -C "tilo-internal-cycle-$TILO_VM_CYCLE" -f "$key"
# Give this overlay a fresh SSH key. Move the backup GPT to the new end,
# leaving the space after Fedora's already-grown root free for the installer.
cat > "$cycle_dir/seed/user-data" <<EOF
#cloud-config
growpart: {mode: 'off'}
resize_rootfs: false
ssh_pwauth: false
users:
  - name: cycle
    shell: /bin/bash
    lock_passwd: true
    sudo: 'ALL=(ALL) NOPASSWD:ALL'
    ssh_authorized_keys: ['$(cat "$key.pub")']
runcmd:
  - [bash, -c, 'set -eu; src=\$(findmnt -no SOURCE / | sed "s/\\[.*//"); disk=/dev/\$(lsblk -no PKNAME "\$src"); sfdisk --relocate gpt-bak-std --no-reread --no-tell-kernel "\$disk"; touch /var/lib/tilo-cycle-gpt-ready; sync']
power_state: {mode: poweroff, timeout: 120, condition: true}
EOF
printf 'instance-id: tilo-cycle-%s\nlocal-hostname: retained-fedora\n' "$TILO_VM_CYCLE" > "$cycle_dir/seed/meta-data"
truncate -s 8M "$cycle_dir/seed.raw"
mkfs.vfat -n CIDATA "$cycle_dir/seed.raw" >/dev/null
mcopy -i "$cycle_dir/seed.raw" "$cycle_dir/seed/user-data" "$cycle_dir/seed/meta-data" ::/
qemu-img convert -f raw -O qcow2 "$cycle_dir/seed.raw" "$cycle_dir/seed.qcow2"
rm -f -- "$cycle_dir/seed.raw"

# First boot only carries the NoCloud seed; every later boot has exactly one
# disk, so firmware auto-created entries cannot differ between snapshots.
cycle_step seed-retained
"$vm" boot --disk "$retained" --serial "$disk_serial" --attach "$cycle_dir/seed.qcow2" --2d --no-tpm
wait_stopped "${TILO_INTERNAL_CYCLE_FIRSTBOOT_SECONDS:-1200}" \
  || die "retained Fedora did not finish cloud-init and power off"
copy_serial fedora-firstboot
"$vm" stop >/dev/null 2>&1 || true
record_step 02-retained-disk ok

# --- 2b. baseline evidence -----------------------------------------------------
phase=retained
# The retained guest reboots directly into the staged installer. Attach the
# development proof port on that boot only, never on the installed system.
[[ $scenario == round-trip ]] || proof=()
"$vm" boot --disk "$retained" --serial "$disk_serial" "$display_arg" --no-tpm "${proof[@]}"
cycle_step wait-for-ssh
wait_ssh 180 || die "retained Fedora did not accept SSH"
cycle_step baseline
guest "test -e /var/lib/tilo-cycle-root-grown && test -e /var/lib/tilo-cycle-gpt-ready" \
  || die "Fedora did not finish preparing its root and partition table"
guest "command -v efibootmgr >/dev/null" || die "the retained Fedora lacks efibootmgr"
guest "install -d -m 0755 $guest_dir"
guest_copy "$evidence_py" "$guest_dir/internal_cycle_evidence.py"
collect 02-baseline
[ "$(jq -r .architecture "$evidence/02-baseline.json")" = "$TILO_VM_ARCH" ] \
  || die "retained Fedora architecture does not match $TILO_VM_ARCH"

# --- 3. copy in the imager and bundle -----------------------------------------
need=$(( $(stat -c %s "$imager") + $(stat -c %s "$esp_image") + $(stat -c %s "$root_image") + (1 << 30) ))
avail="$(guest "df -B1 --output=avail $guest_dir | tail -n 1" | tr -d '[:space:]')"
[ "$avail" -ge "$need" ] || die "retained root has $avail bytes free, the bundle needs $need"
guest "install -d -m 0755 $guest_dir/bundle"
cycle_step copy-installer
guest_copy "$imager" "$guest_dir/imager"
guest_copy "$manifest" "$guest_dir/bundle/"
guest_copy "$esp_image" "$guest_dir/bundle/"
guest_copy "$root_image" "$guest_dir/bundle/"
cycle_step verify-copy
guest "cd $guest_dir && sha256sum imager bundle/*" > "$evidence/03-copied.sha256"
( cd "$(dirname "$imager")" && sha256sum "$(basename "$imager")" | awk '{print $1}' ) \
  | grep -Fxq "$(awk '$2 == "imager" {print $1}' "$evidence/03-copied.sha256")" \
  || die "imager changed in transit"
missing_libs="$(guest "ldd $guest_dir/imager | grep 'not found' || true")"
[ -z "$missing_libs" ] || die "the imager cannot run on the retained Fedora: $missing_libs"
jq -n --arg hostname cycle-tilo --arg username "$TILO_USER" \
  '{schema:1,purpose:"computer",hostname:$hostname,username:$username,full_name:"Cycle User",locale:"en_US.UTF-8",
    keyboard:"us",timezone:"UTC",filesystem:"btrfs"}' > "$storage/profile.json"
guest_copy "$storage/profile.json" "$guest_dir/profile.json"
record_step 03-copy-in ok evidence/03-copied.sha256

# --- 4. stage from the retained OS ------------------------------------------------
arch="$TILO_VM_ARCH"
request() {
  local name="$1" rc=0
  guest "cd $guest_dir && ./imager --tilo-staging-request \
    --manifest bundle/tilo-internal-installer-$arch.json \
    --component staging-esp=bundle/tilo-internal-installer-$arch-esp.img \
    --component staging-root=bundle/tilo-internal-installer-$arch-root.img \
    --target-bytes $target_bytes --profile-json profile.json --out $name.json" \
    > "$evidence/$name-summary.json" || rc=$?
  if (( require_guided && rc == 0 )); then
    jq -e '.guided_install == true' "$evidence/$name-summary.json" >/dev/null \
      || die "the packaged installer does not offer guided installation for this bundle"
  fi
  record_step "$name" "exit-$rc" "evidence/$name-summary.json"
  return "$rc"
}
run_helper() {
  local request_name="$1" progress="$2" rc=0
  # The elevated helper checks the request's parent and its owner before it
  # creates the progress log. Supply absolute paths as the desktop does.
  guest "cd $guest_dir && sudo -n ./imager --tilo-staging-helper $guest_dir/$request_name.json $guest_dir/$progress.jsonl" \
    > "$evidence/$progress.stdout" 2> "$evidence/$progress.stderr" || rc=$?
  guest "cat $guest_dir/$progress.jsonl" > "$evidence/$progress.jsonl" || true
  record_step "$progress" "exit-$rc:$(helper_outcome "$evidence/$progress.jsonl")" "evidence/$progress.jsonl"
  return "$rc"
}
stage() {
  phase=stage
  cycle_step prepare-staging
  request 04-request || die "staging request refused (see evidence/04-request-summary.json)"
  cycle_step write-staging
  run_helper 04-request 04-progress || die "staging helper failed (see evidence/04-progress.jsonl)"
  [ "$(helper_outcome "$evidence/04-progress.jsonl")" = ok ] || die "staging helper did not report ok"
  cycle_step verify-staging
  collect 04-staged
  check 04-check-staged check-staged --baseline "$evidence/02-baseline.json" \
    --staged "$evidence/04-staged.json" --summary "$evidence/04-request-summary.json"
}

case "$scenario" in
  boot-next-busy)
    phase=boot-next-busy
    foreign="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["firmware"]["boot_order"][0])' "$evidence/02-baseline.json")"
    guest "sudo efibootmgr -q -n $foreign"
    collect 08-busy-before
    request 04-request || die "the request builder refused before the helper could decide (see evidence/04-request-summary.json)"
    if run_helper 04-request 04-progress; then die "staging succeeded despite a foreign BootNext"; fi
    [ "$(helper_outcome "$evidence/04-progress.jsonl")" = refused:boot-next-busy ] \
      || die "helper did not refuse with boot-next-busy"
    collect 08-busy-after
    check 08-check-busy check-unstaged --baseline "$evidence/08-busy-before.json" \
      --after "$evidence/08-busy-after.json" --expect-boot-next "$foreign"
    guest "sudo efibootmgr -q -N"
    phase=done
    printf 'PASS\n' > "$out/verdict.txt"
    exit 0
    ;;
  interrupt-resume)
    phase=interrupt
    request 04-request || die "staging request refused (see evidence/04-request-summary.json)"
    operation="$(json_field "$evidence/04-request-summary.json" operation_id)"
    # Observe locally inside Fedora. Repeated SSH reads of an ever-growing
    # file can miss the entire write on fast disks. sudo preserves SUDO_UID
    # for the same request ownership check as the normal and resumed calls.
    guest "cd $guest_dir && sudo -n python3 -I -" < "$dev_dir/interrupt-staging.py" \
      || die "could not interrupt the staging helper during write-root"
    guest "cat $guest_dir/04-progress-killed.jsonl" > "$evidence/04-progress-killed.jsonl"
    [ "$(helper_outcome "$evidence/04-progress-killed.jsonl")" = none ] || die "the killed helper wrote an outcome"
    guest "sudo cat /var/lib/tilo-imager/staging/$operation.json" > "$evidence/08-record-after-kill.json"
    python3 - "$evidence/08-record-after-kill.json" <<'PY' || die "the record does not show an interrupted write-root"
import json, sys
steps = json.load(open(sys.argv[1]))['steps']
write_root = [s['state'] for s in steps if s['step'] == 'write-root']
assert write_root and write_root[-1] == 'intended', write_root
PY
    record_step 08-killed ok evidence/08-record-after-kill.json
    run_helper 04-request 04-progress-resumed || die "the resumed helper failed"
    [ "$(helper_outcome "$evidence/04-progress-resumed.jsonl")" = ok ] || die "the resumed helper did not report ok"
    collect 04-staged
    check 08-check-resumed check-staged --baseline "$evidence/02-baseline.json" \
      --staged "$evidence/04-staged.json" --summary "$evidence/04-request-summary.json"
    phase=done
    printf 'PASS\n' > "$out/verdict.txt"
    exit 0
    ;;
  remove)
    stage
    phase=remove
    operation="$(json_field "$evidence/04-request-summary.json" operation_id)"
    guest "cd $guest_dir && ./imager --tilo-staging-request --action remove --record $operation --out 08-remove.json" \
      > "$evidence/08-remove-summary.json" || die "remove request refused"
    run_helper 08-remove 08-remove-progress || die "remove helper failed"
    [ "$(helper_outcome "$evidence/08-remove-progress.jsonl")" = ok ] || die "remove did not report ok"
    collect 08-removed
    check 08-check-removed check-unstaged --baseline "$evidence/02-baseline.json" --after "$evidence/08-removed.json"
    phase=done
    printf 'PASS\n' > "$out/verdict.txt"
    exit 0
    ;;
esac

stage
summary="$evidence/04-request-summary.json"
target_sectors="$(python3 -c 'import json,sys; t=json.load(open(sys.argv[1]))["target_extent"]; print(t["last_lba"]-t["first_lba"]+1)' "$summary")"
target_gib=$(( target_sectors * 512 >> 30 ))
source "$dev_dir/../usr/share/tilo/install-sizes"
root_gib=$(( (target_sectors * 512 - TILO_ESP_BYTES - TILO_BOOT_BYTES) >> 30 ))

# Disk and Review must both show the staged extent and its encrypted capacity.
# Their order and the surrounding copy can change independently.
check_visible_allocation() {
  local screen=$1 text=$2 gib
  for gib in "$target_gib" "$root_gib"; do
    grep -Eqi "(^|[^0-9.,])${gib}([.,]0+)?[[:space:]]*GiB" <<<"$text" \
      || die "$screen did not show the expected ${gib} GiB allocation"
  done
}

# --- 5. firmware BootNext -> staged live installer -------------------------------
copy_serial fedora-staging
phase=installer
cycle_step boot-installer
guest "sudo systemctl reboot" >/dev/null 2>&1 || true
console="$("$vm" console)"
ic() { python3 "$dev_dir/installer-console.py" --socket "$console" "$@"; }
field() { python3 "$dev_dir/installer-console.py" field "$@"; }
ic wait installer --timeout 600 --save "$evidence/05-disk.json" \
  || die "BootNext did not start the staged installer"
jq -e --arg username "$TILO_USER" '.step == "disk" and .storage.method == "alongside"
  and .storage.staged and .storage.selected == "/dev/vda" and .status == ""
  and .options.hostname == "cycle-tilo" and .account.username == $username' "$evidence/05-disk.json" >/dev/null \
  || die "the staged disk or handoff profile was not selected"
# The console established which disk is selected. Check the visible escape
# route and allocation, independent of how the installer phrases its heading.
wait_screen 05-disk 'Return[[:space:]]+to[[:space:]]+Linux' 10 2 "" stop-at-view-error \
  || die "the staged installer did not show how to return to Linux"
check_visible_allocation Disk "$(ocr_flat "$out/05-disk.txt")"
record_step 05-staged-installer ok 05-disk.txt
ic invoke next@installer || die "installer rejected the staged disk"
ic wait-step account --save "$evidence/06-account.json" || die "installer did not reach Account"
[ "$(field "$evidence/06-account.json" /account/username)" = "$TILO_USER" ] \
  || die "the handoff username did not reach the account screen"
ic invoke set-passphrase@installer --secret passphrase=TILO_PASS --secret confirmation=TILO_PASS \
  || die "installer rejected the startup secret"
ic invoke next@installer || die "installer refused to continue from Account"
ic wait-step media --save "$evidence/06-media.json" || die "installer skipped media consent"
[ "$(field "$evidence/06-media.json" /media/codecs)" = false ] || die "codecs were preselected"
ic invoke next@installer || die "installer refused to skip codecs"
ic wait-step review --save "$evidence/07-plan.json" || die "installer did not reach Review"
[ "$(field "$evidence/07-plan.json" /storage/method)" = alongside ] || die "expected an alongside installation"
[ "$(field "$evidence/07-plan.json" /storage/confirmation_target)" = /dev/vda ] \
  || die "review selected a different disk"
# The console confirmed Review. Wait for the disk warning itself, independent of the heading.
wait_screen 07-review 'Also[[:space:]]+holds[[:space:]]+the[[:space:]]+running[[:space:]]+installer' 10 2 "" stop-at-view-error \
  || die "Review does not state that the disk also holds the running installer"
review="$(ocr_flat "$out/07-review.txt")"
grep -Eqi 'Linux[[:space:]]+stays[[:space:]]+untouched' <<<"$review" \
  || die "Review does not state that the existing system stays untouched"
check_visible_allocation Review "$review"
[ "$(field "$evidence/07-plan.json" /options/hostname)" = cycle-tilo ] \
  || die "Review did not retain the handoff hostname"
jq -n --argjson target_gib "$target_gib" --argjson root_gib "$root_gib" \
  '{review_running_installer_line:true,review_existing_system_untouched:true,plan_target_gib:$target_gib,plan_root_gib:$root_gib}' \
  > "$evidence/07-review.json"
record_step 07-review pass evidence/07-review.json
# Guided alongside confirms with the whole-disk name; the staged live system
# runs from the single virtual disk.
ic invoke set-recovery-promise@installer '{"acknowledged":true}' || die "installer refused the recovery promise"
ic invoke begin@installer.review --phrase /dev/vda || die "installer refused the reviewed disk"
ic wait-install --timeout "${TILO_INTERNAL_CYCLE_MAX_INSTALL_SECONDS:-3600}" --save "$evidence/07-install.json" \
  || die "installer did not reach its Finish screen"
[ "$(field "$evidence/07-install.json" /recovery_key/available)" = true ] || die "missing recovery key"
ic invoke confirm-recovery-saved@installer '{"saved":true}' || die "installer refused the saved-key acknowledgement"
ic invoke power-off@installer || true
wait_stopped 120 || die "graphical Finish action did not power off"
copy_serial installer
"$vm" stop >/dev/null 2>&1 || true
record_step 07-installed ok

# --- 6. BootNext -> installed Tilo, first login, reclaim -------------------------
boot_installed() {
  TILO_SERIAL_SOCKET="$run/serial.sock" "$vm" boot --disk "$retained" --serial "$disk_serial" "$display_arg" --no-tpm
}

# Use the installed account, with no proof port or injected credentials.
# Schedule shutdown so the authenticated command can return before logind
# tears down its session. QEMU's power key can mean sleep on a desktop.
finish_installed() {
  local step=$1 probe=${2:-:}
  phase=authenticated
  console_result=$(printf '%s' "$TILO_PASS" | python3 "$dev_dir/serial-console.py" "$run/serial.sock" --log /dev/null \
    --login-stdin "$TILO_USER" --timeout 45 --deadline 60 --sudo \
    --run "set -e; $probe; systemd-run --quiet --on-active=2s systemctl poweroff" 2>/dev/null) \
    || die "$step: installed console could not complete the check and schedule shutdown"
  wait_stopped 90 || die "$step: installed Tilo did not shut down"
  "$vm" stop >/dev/null 2>&1 || true
  record_step "$step" pass
}

phase=target
cycle_step boot-target
boot_installed
# The first boot consumes greetd's one-time session, as on USB media.
if ! wait_screen 09-target-backup 'Back[[:space:]]+up[[:space:]]+your[[:space:]]+Tilo[[:space:]]+identity' 24 3 "$TILO_PASS" stop-at-view-error; then
  session_failure first-login-problem
  die "the installed Tilo did not unlock and open identity backup"
fi
record_step 09-target-boot ok 09-target-backup.txt
complete_first_login 10
reclaim_started=$SECONDS
last_state=""
while :; do
  state="$(reclaim_state < "$run/serial.log")"
  elapsed=$((SECONDS - reclaim_started))
  if [ "$state" != "$last_state" ]; then
    cycle_step "reclaim-$state"
    last_state=$state
  fi
  case "$state" in
    done|refused|failed) break ;;
    # OnBootSec=3min plus AccuracySec=1min. Allow two more minutes
    # after login for a slow boot before diagnosing a missing service.
    silent) [ "$elapsed" -lt 360 ] || break ;;
  esac
  [ "$elapsed" -lt "${TILO_INTERNAL_CYCLE_RECLAIM_SECONDS:-2400}" ] || break
  "$vm" status | grep -q '^running' || die "installed Tilo stopped before reclaiming"
  sleep 10
done
jq -n --arg state "$state" --argjson seconds "$elapsed" \
  '{state:$state,seconds:$seconds}' > "$evidence/11-reclaim.json"
if [ "$state" != done ]; then
  record_step 11-reclaim fail evidence/11-reclaim.json
  die "storage recovery ended in state $state after ${elapsed}s. Check the target serial log."
fi
record_step 11-reclaim pass evidence/11-reclaim.json
copy_serial target
cycle_step shutdown
finish_installed 11-poweroff 'uname -n'
grep -qx 'cycle-tilo' <<< "$console_result" || die "the installed system did not use the handoff hostname"

# --- 7. cold boot without BootNext -> retained Fedora ---------------------------
phase=retained-final
cycle_step check-retained-boot
"$vm" boot --disk "$retained" --serial "$disk_serial" --2d --no-tpm
wait_ssh 180 || die "the retained Fedora did not boot after the round trip"
collect 12-final
check 12-check-final check-final --baseline "$evidence/02-baseline.json" \
  --staged "$evidence/04-staged.json" --summary "$summary" --final "$evidence/12-final.json"
# Use the firmware entry tied to the checked ESP, without changing BootOrder.
entry=$(jq -er '.facts.tilo_boot_entries[0] | select(test("^[0-9A-Fa-f]{4}$"))' "$evidence/12-check-final.json")
guest "sudo efibootmgr -q -n $entry" || die "cannot select the installed Tilo entry"
guest "sudo systemctl poweroff" >/dev/null 2>&1 || true
wait_stopped 120 || die "retained Fedora did not shut down"
copy_serial retained-final
"$vm" stop >/dev/null 2>&1 || true

# A larger GPT partition is not proof that the person can use that space.
# On the next unlock LUKS should span the partition except for its header,
# and the single-device Btrfs filesystem should span that entire mapping.
phase=second-boot
cycle_step second-unlock
target_reboot_started="$(date +%s)"
boot_installed
sign_in_after_reboot 13-greeter 13-desktop "$target_reboot_started"
root_id=$(jq -er '.facts.tilo_root | select(test("^[0-9a-f-]{36}$"))' "$evidence/12-check-final.json")
# A successful second login can hide a panic during the first shutdown.
# Inspect headers as the signed-in user. Only a fixed marker crosses the console.
probe=$(cat <<'PROBE'
export LC_ALL=C
reports="/var/home/$SUDO_USER/.cache/tilo/crashes"
test ! -d "$reports" || runuser -u "$SUDO_USER" -- find "$reports" -maxdepth 1 -type f -name '*.log' -exec awk 'FNR==1 {session=($0=="tilo session panic")} session && /^contained:/ {if ($2=="no:") print "session-panic"; session=0}' {} +
dev=$(findmnt -nro SOURCE --nofsroot /sysroot | head -1)
partition=$(readlink -e "/dev/disk/by-partuuid/$root_id")
dm=$(basename "$(readlink -e "$dev")")
test -e "/sys/class/block/$dm/slaves/${partition##*/}" && echo root-matched
header=$(cryptsetup luksDump --dump-json-metadata "$partition" | python3 -c 'import json,sys; print(int(json.load(sys.stdin)["segments"]["0"]["offset"]))') || header=
mapped=$(blockdev --getsize64 "$dev") || mapped=
fs=$(btrfs filesystem show --raw /sysroot | awk '$1=="devid" {print $4}')
printf '\ncapacity=%s,%s,%s\n' "$header" "$mapped" "$fs"
PROBE
)
finish_installed 13-poweroff "root_id=$root_id; ${probe//$'\n'/; }"
if grep -qx 'session-panic' <<< "$console_result"; then
  die "the installed desktop panicked before the second login check"
fi
capacity=$(grep -E '^capacity=[0-9]*,[0-9]*,[0-9]*$' <<< "$console_result") || die "no capacity report from the installed system"
IFS=, read -r header mapped fs <<< "${capacity#capacity=}"
echo "LUKS header: ${header:-missing}, mapping: ${mapped:-missing}, filesystem: ${fs:-missing} bytes" >&2
grep -qx 'root-matched' <<< "$console_result" || die "the mounted root does not map the installed Tilo partition"
[[ -n $header && -n $mapped && -n $fs ]] || die "missing capacity measurement"
root_bytes=$(jq -er '.facts.root_bytes' "$evidence/12-check-final.json")
jq -n --argjson root "$root_bytes" --argjson header "$header" --argjson mapped "$mapped" --argjson fs "$fs" \
  '{partition_bytes:$root,header_bytes:$header,mapping_bytes:$mapped,filesystem_bytes:$fs}' \
  > "$evidence/13-capacity.json"
(( header > 0 && mapped + header == root_bytes && fs == mapped )) \
  || die "the unlocked filesystem does not fill the reclaimed partition"
record_step 13-capacity pass evidence/13-capacity.json
phase=done
printf 'PASS\n' > "$out/verdict.txt"
