#!/usr/bin/env bash
# Rotate a verified development disk. Readers choose the highest complete
# generation. A missing marker never makes a partial upload current.
set -euo pipefail
. "$(dirname -- "${BASH_SOURCE[0]}")/lib.sh"
board=${1:?board}
disk=${2:?qcow2}
media=${3:?media directory}
[[ -n ${TILO_PACKAGES_TOKEN:-} ]] || die 'TILO_PACKAGES_TOKEN is required'
require_commit
base=https://code.tilo.so/api/packages/tilo/generic/tilo-vm-disk-latest/aarch64-$board
work=$(mktemp -d "$scratch/board-download.XXXXXXXX")
# Idle and manual jobs can overlap. Claim the board with an immutable PUT
# before reading either marker, so a late writer cannot erase a new disk.
lock=https://code.tilo.so/api/packages/tilo/generic/tilo-vm-disk-lock/aarch64-$board
auth=(-H "Authorization: token $TILO_PACKAGES_TOKEN")
claimed=false
cleanup() {
  rm -rf -- "$work"
  if [[ $claimed == true ]]; then
    curl -fsS -X DELETE "${auth[@]}" "$lock" || die "could not release $lock"
  fi
}
trap cleanup EXIT
code=$(curl -sS -o /dev/null -w '%{http_code}' "${auth[@]}" -X PUT --upload-file "$media/revision" "$lock/revision")
[[ $code == 201 ]] || die "could not claim $lock (HTTP $code). Check for another publisher."
claimed=true

read_remote() {
  local code
  code=$(curl -sS --retry 3 -o "$work/metadata" -w '%{http_code}' "$1") || die "cannot read $1"
  case $code in
    200) [[ -s $work/metadata ]] || die "empty response from $1"
         cat "$work/metadata" ;;
    404) ;;
    *) die "cannot read $1 (HTTP $code)" ;;
  esac
}

generation=0
current=
active=$base
for slot in "$base" "$base-alt"; do
  record=$(read_remote "$slot/generation")
  [[ -n $record ]] || continue
  [[ $record =~ ^([1-9][0-9]{0,14})\ ([0-9a-f]{40})$ ]] || die "invalid generation at $slot"
  number=${BASH_REMATCH[1]}
  revision=${BASH_REMATCH[2]}
  (( number != generation )) || die "duplicate generation $number"
  if (( number > generation )); then
    generation=$number
    current=$revision
    active=$slot
  fi
done
# Before the first rotation only the original package has a revision.
if (( generation == 0 )); then
  current=$(read_remote "$base/revision")
  [[ -z $current || $current =~ ^[0-9a-f]{40}$ ]] || die "invalid revision at $base"
fi
moves_forward "$current" || exit 0
if [[ $current == "$T_COMMIT" ]]; then
  sums=$(read_remote "$active/SHA256SUMS")
  if [[ $sums == "$(<"$media/SHA256SUMS")" ]]; then
    echo "Disk for $board is already published"
    exit 0
  fi
fi

target=$base
if [[ $active == "$base" && -n $current ]]; then target=$base-alt; fi
code=$(curl -sS -o /dev/null -w '%{http_code}' -X DELETE \
  "${auth[@]}" "$target")
[[ $code == 204 || $code == 404 ]] || die "could not replace $target (HTTP $code)"
upload() {
  TILO_PACKAGE_TOKEN=$TILO_PACKAGES_TOKEN TILO_PACKAGE_UPLOAD_WORKERS=2 \
    bash "$repo_root/tools/upload_immutable_packages.sh" "$work/uploads.tsv"
}
# The uploader stripes rows across two workers. Start one disk per worker
# regardless of how many firmware files come before the archive by name.
archive=tilo-dev-$board.img.zst
{
  printf '%s\t%s\n' "$disk" "$target/tilo-vm-$board.qcow2"
  printf '%s\t%s\n' "$media/$archive" "$target/$archive"
  for path in "$media"/*; do
    [[ ${path##*/} == revision || ${path##*/} == "$archive" ]] && continue
    printf '%s\t%s\n' "$path" "$target/${path##*/}"
  done
} > "$work/uploads.tsv"
upload
# Keep the old revision-last contract for clients using the original URL.
printf '%s\t%s\n' "$media/revision" "$target/revision" > "$work/uploads.tsv"
upload
printf '%s %s\n' "$((generation + 1))" "$T_COMMIT" > "$work/generation"
printf '%s\t%s\n' "$work/generation" "$target/generation" > "$work/uploads.tsv"
upload
echo "$target/tilo-dev-$board.img.zst ($T_COMMIT)"
