#!/usr/bin/env bash
# Convert the tested live-installer qcow2 to a compressed raw image that the
# cross-platform Imager can expand and write byte-for-byte.
set -euo pipefail

release_tag="${TILO_INSTALLER_RELEASE_TAG:-${GITHUB_REF_NAME:-}}"
release_repository="${TILO_RELEASE_REPOSITORY:-tilo-os/releases}"
release_server="${TILO_RELEASE_SERVER:-https://github.com}"
[[ "$release_repository" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] \
  || { printf 'release repository must be OWNER/REPOSITORY\n' >&2; exit 2; }
[[ "$release_server" =~ ^https://[^/]+$ ]] \
  || { printf 'release server must be an HTTPS origin\n' >&2; exit 2; }
version="${TILO_INSTALLER_VERSION:-${release_tag#imager-v}}"
channel="${TILO_INSTALLER_CHANNEL:-stable}"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] \
  || { printf 'installer version must be MAJOR.MINOR.PATCH\n' >&2; exit 2; }
case "$channel" in
  stable)
    [ "$release_tag" = "imager-v$version" ] \
      || { printf 'stable installer tag must be imager-vMAJOR.MINOR.PATCH\n' >&2; exit 2; }
    ;;
  rehearsal)
    [ -n "${TILO_INSTALLER_RELEASE_TAG:-}" ] \
      && [ -n "${TILO_INSTALLER_VERSION:-}" ] \
      && [[ "$release_tag" =~ ^rehearsal-[0-9a-fA-F]{40}$ ]] \
      || { printf 'rehearsal media require an explicit source-bound tag and version\n' >&2; exit 2; }
    ;;
  *) printf 'installer channel must be stable or rehearsal\n' >&2; exit 2 ;;
esac

# The release exports the internal bundle from this same conversion.
keep_raw=false
bundle_out=
case ${1:-} in
  --keep-raw) keep_raw=true; shift ;;
  --bundle-out) bundle_out=${2:?missing bundle destination}; shift 2 ;;
esac
input="${1:?usage: package-install-medium.sh [--keep-raw | --bundle-out DIR] INSTALLER.qcow2 ARCH [OUT]}"
arch="${2:?missing architecture}"
out="${3:-dist/tilo-installer}"
profile="${TILO_HARDWARE_PROFILE:-generic}"
case "$arch" in x86_64|aarch64) ;; *) printf 'unsupported architecture: %s\n' "$arch" >&2; exit 2 ;; esac
command -v qemu-img >/dev/null
command -v zstd >/dev/null
command -v jq >/dev/null
test -s "$input"
provenance="$(python3 "$(dirname "${BASH_SOURCE[0]}")/media-provenance.py" validate "$input" "$arch" "$profile")"

mkdir -p "$out"
suffix=""
[ "$profile" = generic ] || suffix="-$profile"
base="tilo-installer-linux-${arch}${suffix}.img"
raw="$out/$base"
archive="$raw.zst"
if [[ -n $bundle_out ]]; then
  # Reject backing files and external data before conversion. The exporter
  # only sees the converted bytes and cannot check the QCOW2 header itself.
  dev="$(dirname "${BASH_SOURCE[0]}")/../../../os/dev"
  virtual_size=$(python3 -I "$dev/internal-bundle.py" qcow2-size "$input")
fi
qemu-img convert -p -f qcow2 -O raw "$input" "$raw"
image_size="$(stat -c %s "$raw")"
if [[ -n $bundle_out ]]; then
  [[ $image_size == "$virtual_size" ]] || { echo 'converted disk has the wrong size' >&2; exit 1; }
  # Both readers use the same frozen disk. The exporter mounts only its
  # private copies. Even on compression failure, join it before cleanup.
  (
    started=$SECONDS
    TMPDIR=/var/tmp bash "$dev/export-internal-bundle.sh" "$raw" "$arch" "$release_tag" "$bundle_out"
    printf 'TILO_INSTALLER_MEDIUM_TIMING phase=bundle seconds=%s\n' "$((SECONDS - started))"
  ) &
  bundle_pid=$!
  trap 'wait "$bundle_pid" || true' EXIT
fi
image_sha256="$(bash "$(dirname "${BASH_SOURCE[0]}")/compress-raw.sh" "$raw" "$archive" --threads=0 -10)"
archive_sha256="$(sha256sum "$archive" | awk '{print $1}')"
archive_size="$(stat -c %s "$archive")"
printf '%s  %s\n' "$archive_sha256" "${archive##*/}" >"$archive.sha256"
if [[ -n $bundle_out ]]; then
  if ! wait "$bundle_pid"; then
    trap - EXIT
    echo 'the internal bundle did not export from the tested medium' >&2
    exit 1
  fi
  trap - EXIT
fi
if ! "$keep_raw"; then rm -f "$raw"; fi

jq -n \
  --arg name 'Tilo' \
  --arg version "$version" \
  --arg channel "$channel" \
  --arg arch "$arch" \
  --arg hardware_profile "$profile" \
  --argjson provenance "$provenance" \
  --arg url "${release_server}/${release_repository}/releases/download/${release_tag}/$(basename "$archive")" \
  --arg archive_sha256 "$archive_sha256" \
  --argjson archive_size "$archive_size" \
  --arg image_sha256 "$image_sha256" \
  --argjson image_size "$image_size" \
  '{name:$name,version:$version,channel:$channel,arch:$arch,hardware_profile:$hardware_profile,provenance:$provenance,url:$url,archive_sha256:$archive_sha256,archive_size:$archive_size,image_sha256:$image_sha256,image_size:$image_size}' \
  >"$out/catalog-${arch}${suffix}.json"
