#!/usr/bin/env bash
# The live installer medium a release publishes, from an OS release image this
# tree composed, with its internal bundle and the release payload beside it.
#
#   installer-release-medium.sh [--disk] ARCH IMAGE_DIR OUT [SELECTION_DIR]
#   installer-release-medium.sh --package ARCH DISK_DIR OUT
#
# --disk stops at the verified live disk so its VM cycle can start while
# --package prepares the download and internal bundle from the same bytes.
#
# IMAGE_DIR is an OS image build left: the OCI layout `oci/` and the digest that names it
# (os/image/build-layer.sh compose). The medium itself is tools/ci/publish/installer-medium.sh's,
# the same one the server and development media use, so nothing here rebuilds an OS image, a
# package set or an installer layer.
#
# OUT receives
#   disk.qcow2, disk.qcow2.sha256, disk.qcow2.hardware.json, source.json
#                                    the medium, the media provenance the disk step wrote,
#                                    and the image it was made from
#   tilo-installer-linux-ARCH.img.zst and .sha256, catalog-ARCH.json and .sha256
#                                    the release payload the Imager downloads and writes,
#                                    with the catalog entry that names its bytes
#   bundle/, internal-catalog-ARCH.json
#                                    the USB-free internal bundle (os/dev/export-internal-bundle.sh)
#                                    and the catalog entry that names its package
#   artifacts.sha256                 every file above
#
# A release identity is TILO_INSTALLER_RELEASE_TAG, TILO_INSTALLER_VERSION and
# TILO_INSTALLER_CHANNEL, as apps/imager/packaging/package-install-medium.sh reads them; without
# them it follows the run's ref, as every release step does.
#
# With TILO_INSTALLER_TARGET_OCI naming an offline target (installer-medium.sh's own variables
# beside it), the medium carries that target and is packaged only as a qcow2: the Windows host
# writes it directly, and the raw payload and the internal bundle would be second copies of the
# same disk.
set -euo pipefail
. "$(dirname -- "${BASH_SOURCE[0]}")/lib.sh"
cd "$repo_root"

mode=all
case ${1:-} in
  --disk|--package) mode=${1#--}; shift ;;
esac
arch=${1:?usage: installer-release-medium.sh ARCH IMAGE_DIR OUT [SELECTION_DIR]}
in=${2:?}
out=${3:?}
case $arch in x86_64|aarch64) ;; *) die "unknown architecture: $arch" ;; esac
[[ $(uname -m) == "$arch" ]] || die "the $arch medium builds natively, not on $(uname -m)"
# Candidate builds pass the reviewed release ID even before a tag exists.
# Direct tag dispatches can supply it via T_REF. Development media use 0.0.0.
case ${T_REF:-} in
  tag:imager-v*) default_tag=${T_REF#tag:} ;;
  *) default_tag=imager-v0.0.0 ;;
esac
release_tag=${TILO_INSTALLER_RELEASE_TAG:-$default_tag}
version=${TILO_INSTALLER_VERSION:-${release_tag#imager-v}}
channel=${TILO_INSTALLER_CHANNEL:-stable}
[[ $release_tag =~ ^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$ ]] || die "release tag is not a release identity: $release_tag"

if [[ $mode == package ]]; then
  [[ $# == 3 && -z ${TILO_INSTALLER_TARGET_OCI:-} ]] || die 'package takes only a prepared release disk'
  [[ -d $in && -f $in/source.json && ! -L $in/source.json ]] || die 'missing disk source record'
  case "$(realpath -m "$in")/" in
    "$(realpath -m "$out")/"*) die 'the package output must not contain its input' ;;
  esac
  source_digest=$(jq -er '.source_image_digest | select(test("^sha256:[0-9a-f]{64}$"))' "$in/source.json")
  rm -rf "$out"
  mkdir -p "$out"
  for file in disk.qcow2 disk.qcow2.sha256 disk.qcow2.hardware.json source.json; do
    [[ -f $in/$file && -s $in/$file && ! -L $in/$file ]] || die "missing regular file $file"
    cp --reflink=auto "$in/$file" "$out/$file"
  done
  modprobe loop 2>/dev/null || true
else
  [[ -f $in/oci/index.json ]] || die "$in holds no OS image layout (oci/)"
  [[ -f $in/digest ]] || die "$in names no image (digest)"
  source_digest=$(tr -d '[:space:]' < "$in/digest")
  [[ $source_digest =~ ^sha256:[0-9a-f]{64}$ ]] || die "$in/digest does not name an image: $source_digest"

  unset TILO_INSTALLER_RELEASE_TARGET_DIR
  if [[ -n ${4:-} ]]; then
    TILO_INSTALLER_RELEASE_TARGET_DIR=$(python3 -I tools/ci/publish/installer_target.py select "$4" --arch "$arch")
    export TILO_INSTALLER_RELEASE_TARGET_DIR
  fi

  rm -rf "$out"
  mkdir -p "$out"

  # A medium only this run's own steps and the cycle's guest read: uncompressed, and with the
  # Btrfs live root the internal bundle's export shrinks.
  export TILO_INSTALLER_ROOTFS=btrfs TILO_QCOW2_COMPRESS=0
  started=$SECONDS
  bash tools/ci/publish/installer-medium.sh "$arch" "$in" "$out" \
    || die "the $arch installer medium did not build"
  printf 'TILO_INSTALLER_MEDIUM_TIMING phase=medium seconds=%s\n' "$((SECONDS - started))"
fi

[[ -s $out/disk.qcow2 ]] || die "no installer medium was written"
[[ -f $out/disk.qcow2.hardware.json ]] || die "the medium carries no media provenance"
medium_sha=$(sha256sum "$out/disk.qcow2" | awk '{print $1}')
[[ $(awk '{print $1}' "$out/disk.qcow2.sha256") == "$medium_sha" ]] \
  || die "the medium's own checksum does not name its bytes"
jq -e --arg arch "$arch" --arg digest "$source_digest" --arg disk "$medium_sha" \
  --arg hardware "$(sha256sum "$out/disk.qcow2.hardware.json" | awk '{print $1}')" '
  .architecture == $arch and .source_image_digest == $digest and
  .medium_file == "disk.qcow2" and .medium_sha256 == $disk and
  .media_provenance_sha256 == $hardware' "$out/source.json" >/dev/null \
  || die "source.json does not match the $arch image, disk or hardware record"
if [[ $mode == disk ]]; then
  printf 'verified the %s installer disk from %s\n' "$arch" "$source_digest"
  exit 0
fi

archive=
if [ -n "${TILO_INSTALLER_TARGET_OCI:-}" ]; then
  # A preloaded target's medium is written to a disk by the Windows host; the raw payload and
  # the internal bundle would package the same bytes again for a path that never reads them.
  printf 'offline target medium: the qcow2 is the artifact; no raw payload or internal bundle\n'
else
  # Check the QCOW2 before qemu-img opens it. The bundle exporter will see
  # only the raw disk, so it cannot reject a backing file or external data.
  virtual_size=$(python3 -I os/dev/internal-bundle.py qcow2-size "$out/disk.qcow2")
  raw="$out/tilo-installer-linux-$arch.img"
  bundle_work="$(mktemp -d "${TMPDIR:-/var/tmp}/tilo-internal-bundle.XXXXXX")"
  trap 'rm -f -- "$raw"; rm -rf "$bundle_work"' EXIT
  started=$SECONDS
  TILO_INSTALLER_RELEASE_TAG=$release_tag TILO_INSTALLER_VERSION=$version \
    TILO_INSTALLER_CHANNEL=$channel \
    bash apps/imager/packaging/package-install-medium.sh --keep-raw "$out/disk.qcow2" "$arch" "$out" \
    || die "the $arch release payload did not package"
  printf 'TILO_INSTALLER_MEDIUM_TIMING phase=package seconds=%s\n' "$((SECONDS - started))"

  [[ $(stat -c %s "$raw") == "$virtual_size" ]] || die "converted disk has the wrong size"
  archive="tilo-installer-linux-$arch.img.zst"
  catalog="catalog-$arch.json"
  [[ -s $out/$archive && -s $out/$archive.sha256 && -s $out/$catalog ]] \
    || die "the release payload is incomplete"
  archive_sha=$(jq -er '.archive_sha256' "$out/$catalog")
  [[ $archive_sha =~ ^[0-9a-f]{64}$ && $(<"$out/$archive.sha256") == "$archive_sha  $archive" ]] \
    || die "the catalog and checksum disagree about the release payload"
  [[ $(jq -er '.image_sha256' "$out/$catalog") =~ ^[0-9a-f]{64}$ ]] \
    || die "the catalog names no image"
  (cd "$out" && sha256sum "$catalog") > "$out/$catalog.sha256"

  started=$SECONDS
  TMPDIR=/var/tmp bash os/dev/export-internal-bundle.sh \
    "$raw" "$arch" "$release_tag" "$bundle_work/bundle-out" \
    || die "the internal bundle did not export from the tested medium"
  rm -f -- "$raw"
  mv "$bundle_work/bundle-out/bundle" "$out/bundle"
  mv "$bundle_work/bundle-out/internal-catalog-$arch.json" "$out/internal-catalog-$arch.json"
  rm -rf "$bundle_work"
  trap - EXIT
  printf 'TILO_INSTALLER_MEDIUM_TIMING phase=bundle seconds=%s\n' "$((SECONDS - started))"
fi

# Pin the two large files to the digests recorded by their producers.
# The final read must match those original bytes, even after bundle export.
(
  cd "$out"
  printf '%s  disk.qcow2\n' "$medium_sha"
  if [[ -n $archive ]]; then printf '%s  %s\n' "$archive_sha" "$archive"; fi
  find . -type f ! -path ./artifacts.sha256 ! -path ./disk.qcow2 ! -path "./$archive" -printf '%P\0' \
    | xargs -0 -r sha256sum --
) | LC_ALL=C sort -k2 > "$out/artifacts.sha256"
(cd "$out" && sha256sum --check --strict artifacts.sha256 >/dev/null) \
  || die "the artifacts do not match their own checksums"
printf 'built the %s installer release medium from %s\n' "$arch" "$source_digest"
