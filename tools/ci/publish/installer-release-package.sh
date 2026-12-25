# shellcheck shell=bash
# Sourced by installer-release-medium.sh after validating the disk. Keep
# packaging changes out of the disk builder's input set.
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
