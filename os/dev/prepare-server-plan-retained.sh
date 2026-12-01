#!/usr/bin/env bash
# The prepared retained Fedora the server plan install proof boots: Fedora Cloud
# Base (UEFI, pinned by SHA-256) grown into the machine the proof stages from,
# with cloud-init done, its root grown, the staging tools installed and its user
# present, powered off clean.
#
#   ./os/dev/prepare-server-plan-retained.sh \
#       [--fedora-image PATH | --fedora-url URL] [--fedora-sha256 SHA256] \
#       [--root-growth-gib GIB] [--out DIRECTORY]
#
# The proof (os/dev/test-server-plan-install-cycle.sh) backs each cycle's
# overlay with OUT/prepared.qcow2 instead of repeating this machine's first
# boot and its dnf install, so this runs once and is cached by the check that
# calls it (server-plan-retained). The image is flattened and names no backing
# file, so it stands alone wherever it is copied.
#
# No key is baked in. The proof injects its per-cycle SSH key on its own boot
# through a NoCloud seed, so a cached image never holds one.
#
# The pin is here, not in the proof: changing the image or this script changes
# what the check keys its result by, so a prepared image is never reused across
# a different Fedora.
set -euo pipefail

dev_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
vm="$dev_dir/vm.sh"

die() { printf 'server plan retained: %s\n' "$*" >&2; exit 1; }
note() { printf 'server plan retained: %s\n' "$*" >&2; }

# The same Fedora Cloud Base the Linux VM end-to-end check pins.
default_fedora_url="https://download.fedoraproject.org/pub/fedora/linux/releases/44/Cloud/x86_64/images/Fedora-Cloud-Base-Generic-44-1.7.x86_64.qcow2"
default_fedora_sha256="28680fe5b371a5a82ebf43a31926e086a168e59949d03969c5093e7071f90b7f"

fedora_image="" fedora_url="" fedora_sha256="" root_growth_gib=50 out=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --fedora-image) fedora_image="${2:-}"; shift 2 ;;
    --fedora-url) fedora_url="${2:-}"; shift 2 ;;
    --fedora-sha256) fedora_sha256="${2:-}"; shift 2 ;;
    --root-growth-gib) root_growth_gib="${2:-}"; shift 2 ;;
    --out) out="${2:-}"; shift 2 ;;
    -h|--help) sed -n '2,/^set -euo pipefail/{/^set -euo pipefail/!p}' "$0"; exit 0 ;;
    *) printf 'unknown option: %s\n' "$1" >&2; exit 2 ;;
  esac
done

[ -n "$fedora_sha256" ] || fedora_sha256="$default_fedora_sha256"
[[ "$fedora_sha256" =~ ^[0-9a-f]{64}$ ]] || die '--fedora-sha256 must pin the Fedora Cloud Base image'
[ -z "$fedora_image" ] || [ -z "$fedora_url" ] || die 'pass at most one of --fedora-image or --fedora-url'
[ -n "$fedora_image" ] || fedora_url="${fedora_url:-$default_fedora_url}"
[[ "$root_growth_gib" =~ ^[0-9]+$ ]] && [ "$root_growth_gib" -ge 1 ] \
  || die '--root-growth-gib must be a positive number of GiB'

export TILO_VM_ARCH="${TILO_VM_ARCH:-$(uname -m)}"
[ "$TILO_VM_ARCH" = x86_64 ] || die 'the server plan retained image is the x86_64 Fedora Cloud Base image'

required=(qemu-img sfdisk mkfs.vfat mcopy curl sha256sum truncate jq)
for tool in "${required[@]}"; do
  command -v "$tool" >/dev/null 2>&1 || die "missing required tool: $tool"
done
[ "${TILO_ACCEL:-auto}" = tcg ] || { [ -c /dev/kvm ] && [ -r /dev/kvm ] && [ -w /dev/kvm ]; } \
  || die '/dev/kvm is not usable (set TILO_ACCEL=tcg only for a deliberately slow diagnostic pass)'

out="${out:-$PWD/server-plan-retained-artifacts}"
rm -rf "$out"
mkdir -p "$out"
out="$(cd "$out" && pwd)"
storage="$(dirname "$out")/.$(basename "$out")-storage"
rm -rf "$storage"
mkdir -p "$storage"
export TILO_VM_CYCLE="${TILO_VM_CYCLE:-server-plan-retained-$$}"
export TILO_RUN="${TILO_RUN:-$storage/run}"
export TILO_MEM="${TILO_MEM:-4096}"
export TILO_BOOT_WAIT_SECS="${TILO_BOOT_WAIT_SECS:-1800}"
mkdir -p "$TILO_RUN"

serial_tail() {
  [ ! -f "$TILO_RUN/serial.log" ] || {
    printf -- '--- retained serial (last 60 lines):\n' >&2
    tr -d '\000' < "$TILO_RUN/serial.log" | tail -n 60 >&2 || true
  }
}
cleanup() {
  "$vm" stop >/dev/null 2>&1 || true
  rm -rf "$storage"
}
trap cleanup EXIT

if [ -z "$fedora_image" ]; then
  fedora_image="$storage/fedora-cloud-base.qcow2"
  note "fetching the pinned Fedora Cloud Base image"
  curl --fail --location --silent --show-error --proto '=https' --tlsv1.2 -o "$fedora_image" "$fedora_url"
fi
[ -f "$fedora_image" ] || die "Fedora image not found: $fedora_image"
[ "$(sha256sum "$fedora_image" | awk '{print $1}')" = "$fedora_sha256" ] \
  || die 'Fedora Cloud Base image does not match its pinned SHA-256'

# The base is grown with an overlay of a larger virtual size, and the guest
# moves its own backup GPT header and grows its root at this boot: no gigabyte
# raw copy is written by the test machine.
base_gib="$(qemu-img info --output=json "$fedora_image" | jq -r '."virtual-size"' | awk '{printf "%d", ($1 + 1073741823) / 1073741824}')"
overlay="$storage/retained-overlay.qcow2"
qemu-img create -f qcow2 -F qcow2 -b "$(realpath "$fedora_image")" \
  "$overlay" "$((base_gib + root_growth_gib))G" >/dev/null

seed="$storage/seed"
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
runcmd:
  - [bash, -c, 'set -e; src=\$(findmnt -no SOURCE / | sed "s/\\[.*//"); disk=/dev/\$(lsblk -no PKNAME "\$src"); sfdisk --relocate gpt-bak-std --no-reread --no-tell-kernel "\$disk" || true; part=\$(cat /sys/class/block/\$(basename "\$src")/partition); growpart "\$disk" "\$part"; case \$(findmnt -no FSTYPE /) in btrfs) btrfs filesystem resize max / ;; ext4) resize2fs "\$src" ;; xfs) xfs_growfs / ;; esac; for try in 1 2 3; do dnf install -y --setopt=install_weak_deps=False podman util-linux efibootmgr >/dev/null && break; [ "\$try" = 3 ] && exit 1; sleep 10; done; command -v podman >/dev/null; command -v efibootmgr >/dev/null; touch /var/lib/tilo-cycle-root-grown; printf "tilo-server-plan-retained: ready\n" > /dev/ttyS0 || printf "tilo-server-plan-retained: ready\n" > /dev/console; sync']
power_state: {mode: poweroff, timeout: 120, condition: true}
EOF
printf 'instance-id: tilo-server-plan-prepared\nlocal-hostname: retained-fedora\n' > "$seed/meta-data"
truncate -s 8M "$storage/seed.raw"
mkfs.vfat -n CIDATA "$storage/seed.raw" >/dev/null
mcopy -i "$storage/seed.raw" "$seed/user-data" "$seed/meta-data" ::/

note 'booting the retained Fedora to grow its root and install the staging tools'
"$vm" boot --disk "$overlay" --serial tilo-retained-disk \
  --attach "$storage/seed.raw" --2d --no-tpm \
  || die 'the retained Fedora did not start'
for i in $(seq 1 1200); do
  "$vm" status | grep -q '^stopped' && break
  [ "$i" -lt 1200 ] || { serial_tail; die 'the retained Fedora did not finish cloud-init and power off'; }
  sleep 1
done
"$vm" stop >/dev/null 2>&1 || true
# The line the guest prints only after its root grew and its staging tools
# installed: a cached image that failed either is never served as ok.
grep -aq 'tilo-server-plan-retained: ready' "$TILO_RUN/serial.log" \
  || { serial_tail; die 'the retained Fedora did not report its root grown and its staging tools installed'; }
note 'the retained Fedora is grown with podman and efibootmgr installed'

prepared="$out/prepared.qcow2"
qemu-img convert -f qcow2 -O qcow2 "$overlay" "$prepared"
qemu-img info --output=json "$prepared" | jq -e '."backing-filename" == null' >/dev/null \
  || die 'the prepared image still names a backing file'
virtual_size="$(qemu-img info --output=json "$prepared" | jq -r '."virtual-size"')"
jq -n --arg fedora "$fedora_sha256" \
  --arg prepared "$(sha256sum "$prepared" | awk '{print $1}')" \
  --argjson bytes "$(stat -c %s "$prepared")" \
  --argjson virtual_size "$virtual_size" \
  --argjson root_growth_gib "$root_growth_gib" \
  '{fedora_image_sha256:$fedora,prepared_sha256:$prepared,prepared_bytes:$bytes,
    virtual_size:$virtual_size,root_growth_gib:$root_growth_gib}' > "$out/receipt.json"
printf 'server plan retained: prepared %s (%s bytes, %s virtual)\n' \
  "$prepared" "$(stat -c %s "$prepared")" "$virtual_size"
