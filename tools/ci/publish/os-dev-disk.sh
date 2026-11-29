#!/usr/bin/env bash
# Main's dev image installed onto a disk, as `tilo-vm vm create` takes it and os-acceptance-ARCH
# boots it: never booted itself (they boot throwaway overlays of it), uncompressed so they read it
# fast (publication compresses it), following the dev channel of ARCH. As root in a micro-VM
# step. Nothing here holds a secret or publishes.
#
#   os-dev-disk.sh ARCH DEV OUT   DEV: os-dev-image-ARCH's layout; the disk into OUT/disk
#
# DEV/revision names the commit the disk is of. The development loop's image
# (os-dev-image-lean-ARCH) names none (development-loop): its disk (os-dev-disk-lean-ARCH) reads
# no Git, takes the image's clock for the install's and is never published.
set -euo pipefail
. "$(dirname -- "${BASH_SOURCE[0]}")/lib.sh"
cd "$repo_root"

arch=${1:?usage: os-dev-disk.sh ARCH DEV OUT}
dev=${2:?}
out=${3:?}
[[ $(uname -m) == "$arch" ]] || die "the $arch image installs natively, not on $(uname -m)"
[[ -f $dev/oci/index.json ]] || die "$dev holds no image layout (oci/)"

missing=()
for p in dosfstools btrfs-progs systemd-container binutils qemu-img jq cryptsetup mtools zstd procps-ng skopeo curl; do
  rpm -q "$p" >/dev/null 2>&1 || missing+=("$p")
done
command -v podman >/dev/null || missing+=(podman skopeo fuse-overlayfs e2fsprogs util-linux python3)
((${#missing[@]} == 0)) || dnf install -y --setopt=install_weak_deps=False "${missing[@]}" >/dev/null
modprobe fuse 2>/dev/null || true
modprobe loop 2>/dev/null || true
use_cosign
rm -rf "$out"
mkdir -p "$out/disk"

if [[ $(cat "$dev/revision") == development-loop ]]; then
  revision=development-loop
else
  revision=$(git rev-parse --verify HEAD) || die 'the disk names its commit: git = true'
fi
id=$(load_for_disk "$dev/oci")
[[ $(podman image inspect --format '{{.Digest}}' "$id") == "$(cat "$dev/digest")" ]] || die "$dev/oci is not the image $dev/digest names"
podman tag "$id" localhost/tilo-vm:ci
if [[ $revision == development-loop ]]; then
  SOURCE_DATE_EPOCH=$(podman image inspect --format '{{index .Labels "org.tilo.source-date-epoch"}}' "$id")
  [[ $SOURCE_DATE_EPOCH =~ ^[1-9][0-9]*$ ]] || die "the dev image carries no clock but '$SOURCE_DATE_EPOCH'"
  export SOURCE_DATE_EPOCH
fi
export TILO_DISTROBOX= TILO_VM_ARCH=$arch TMPDIR=/var/tmp TILO_USER=tester TILO_PASS=tilo
if [[ $arch == aarch64 ]]; then export TILO_DEV_DIRECT_BUNDLE_DIR=$out/disk/direct-boot; fi
# The install's log is written on this guest's own disk and copied into the outputs once it
# ends. A descriptor held open on the outputs' share for the whole install went bad partway
# (writes to it failed with EBADF while new opens of the same file succeeded): tee, writing
# bootc's output there, then failed the install after it had completed, and every message
# after that point, the die that said why among them, was lost with it. Its lines also go to the
# step's own log as they come, each stamped with the seconds since the install began: written
# only to the file, an install that hung (r815a7574c4: 8,853 s, then its timeout) left a log of
# nothing but t's own lines, and one that passed said nothing of where its 30 minutes went.
log=$scratch/install.log
started=$SECONDS
set +e
TILO_IMAGE=localhost/tilo-vm:ci TILO_SKIP_BUILD=1 TILO_OUTPUT=$scratch/dev-disk TILO_RUN=$scratch/dev-disk-run \
  TILO_DISK_SIZE=64G TILO_TARGET_IMGREF="registry.tilo.so/tilo/tilo-vm:$arch-ci" \
  bash os/dev/build-image.sh 2>&1 \
  | while IFS= read -r line; do printf '[+%ss] %s\n' "$((SECONDS - started))" "$line"; done \
  | tee "$log"
status=${PIPESTATUS[0]}
set -e
cp "$log" "$out/install.log"
(( status == 0 )) || die 'the dev image does not install onto a disk'
mv "$scratch/dev-disk/qcow2/disk.qcow2" "$out/disk/disk.qcow2"
printf '%s\n' "$revision" > "$out/disk/revision"
cp "$dev/digest" "$out/disk/image-digest"
printf 'installed %s of %s\n' "$(cat "$dev/digest")" "$revision"
