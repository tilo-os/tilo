#!/usr/bin/env bash
# Publish main's board dev image and its flashable disk,
# from what `os-image.sh board` left in OUT, with the development key's signature
# sign-dev-os-board-<board> wrote beside it: under the development-only name tilo-vm, which
# devices accept only with that signature (os/etc/containers/policy.json).
#
#   os-board-publish.sh BOARD OUT MEDIA
#
# Pushes registry.tilo.so/tilo/tilo-vm:main-<commit7>-BOARD, which `tilo-vm vm upgrade --from
# sha:<commit>` takes for that board, and moves tilo-vm:BOARD-ci, the board's dev channel, to it.
# Then replaces the disk in the generic package tilo-vm-disk-latest/aarch64-BOARD
# (QCOW2, verified raw archive, checksums and boot files’ sources). Both move only forward
# along main: when the commit they name now is this one's ancestor. Logs in with an identity token for
# registry.tilo.so (oci-publish.sh); the disk goes up with TILO_PACKAGES_TOKEN.
set -euo pipefail
here=$(dirname -- "${BASH_SOURCE[0]}")
. "$here/lib.sh"
board=${1:?usage: os-board-publish.sh BOARD OUT MEDIA}
out=${2:?usage: os-board-publish.sh BOARD OUT MEDIA}
[[ $(channel) == dev ]] || die "board dev images publish from main only; this run is for $T_REF"
require_commit
[[ $(cat "$out/board") == "$board" ]] || die "$out holds the image of $(cat "$out/board"), not $board"
[[ $(cat "$out/revision") == "$T_COMMIT" ]] || die "$out holds the image of $(cat "$out/revision"), the run is for $T_COMMIT"
[[ -s $out/disk/disk.qcow2 ]] || die "no flashable disk in $out/disk"
[[ -s $out/signature ]] || die "$out holds no signature: the check needs sign-dev-os-board-$board"
media=${3:?usage: os-board-publish.sh BOARD OUT MEDIA}
disk=tilo-vm-$board.qcow2
raw=tilo-dev-$board.img
# Check every export before publishing even the first tag. The same commit
# can have two independent disk builds, with distinct filesystem UUIDs.
for name in board revision digest; do
  [[ -s $out/$name && $(<"$out/$name") == "$(<"$media/$name")" ]] || die "media $name differs from the signed build"
done
disk_hash=$(sha256sum < "$out/disk/disk.qcow2" | cut -d' ' -f1)
[[ $(<"$media/$disk.sha256") == "$disk_hash  $disk" ]] || die "media was exported from a different disk"
[[ -s $media/$raw.zst && -s $media/$raw.sha256 ]] || die "missing raw media for $board"
# Only the files covered by the export's manifest go to the package.
export LC_ALL=C
files=()
for path in "$media"/*; do
  name=${path##*/}
  [[ -f $path && ! -L $path && $name =~ ^[a-zA-Z0-9._-]+$ ]] || die "invalid media file: $name"
  [[ $name == SHA256SUMS ]] || files+=("$name")
done
manifest=$(cd "$media" && sha256sum -- "${files[@]}")
[[ $manifest == "$(<"$media/SHA256SUMS")" ]] || die "media checksums differ"

repository=registry.tilo.so/tilo/tilo-vm
moving=$board-ci
tags=("main-${T_COMMIT:0:7}-$board")

# With TILO_PUBLISH_DRY_RUN the tag is looked up in the layout oci-publish.sh writes instead.
ref=docker://$repository:$moving
[[ -n ${TILO_PUBLISH_DRY_RUN:-} ]] && ref=oci:$TILO_PUBLISH_DRY_RUN/$repository:$moving
current=$(skopeo inspect --format '{{index .Labels "org.opencontainers.image.revision"}}' "$ref" 2>/dev/null) || current=
moves_forward "$current" && tags+=("$moving")
bash "$here/oci-publish.sh" dev "$repository" "$out" "${tags[@]}"

latest=https://code.tilo.so/api/packages/tilo/generic/tilo-vm-disk-latest/aarch64-$board
staged=$scratch/board-disk
mkdir -p "$staged"
# Write revision last so readers only see a complete set of files.
: > "$staged/uploads.tsv"
stage() {
  local path=$1 name=$2
  if [[ -n ${TILO_PUBLISH_DRY_RUN:-} ]]; then
    local dest=$TILO_PUBLISH_DRY_RUN/packages/aarch64-$board
    mkdir -p "$dest"
    cp "$path" "$dest/$name"
  else
    printf '%s\t%s\n' "$path" "$latest/$name" >> "$staged/uploads.tsv"
  fi
}
stage "$out/disk/disk.qcow2" "$disk"
for name in "${files[@]}" SHA256SUMS; do
  [[ $name == revision ]] || stage "$media/$name" "$name"
done
if [[ -n ${TILO_PUBLISH_DRY_RUN:-} ]]; then
  stage "$media/revision" revision
  exit 0
fi
[[ -n ${TILO_PACKAGES_TOKEN:-} ]] || die 'TILO_PACKAGES_TOKEN is required: the check needs secrets = ["TILO_PACKAGES_TOKEN"]'
code=$(curl -sS --retry 3 -o "$staged/current" -w '%{http_code}' "$latest/revision")
case $code in
  200)
    current=$(<"$staged/current")
    [[ $current =~ ^[0-9a-f]{40}$ ]] || die "invalid revision at $latest"
    moves_forward "$current" || exit 0
    ;;
  404) ;;
  *) die "could not check $latest/revision (HTTP $code)" ;;
esac
auth=(-H "Authorization: token $TILO_PACKAGES_TOKEN")
code=$(curl -sS -o /dev/null -w '%{http_code}' -X DELETE "${auth[@]}" "$latest")
[[ $code == 204 || $code == 404 ]] || die "could not replace $latest (HTTP $code)"
upload() {
  TILO_PACKAGE_TOKEN=$TILO_PACKAGES_TOKEN TILO_PACKAGE_UPLOAD_WORKERS=2 \
    bash "$repo_root/tools/upload_immutable_packages.sh" "$staged/uploads.tsv"
}
upload
: > "$staged/uploads.tsv"
stage "$media/revision" revision
upload
echo "$latest/$raw.zst ($T_COMMIT)"
