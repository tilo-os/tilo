#!/usr/bin/env bash
# The build half of an image: build CONTAINERFILE in CONTEXT into an OCI archive under OUT,
# with its manifest digest beside it (OUT/image.oci.tar, OUT/digest). It holds no secrets and
# pushes nothing, so it runs anywhere, also for a working tree before it lands.
#
# usage: oci-build.sh CONTEXT CONTAINERFILE OUT [--build-arg K=V]...
#
# Runs in the buildah image as root in a micro-VM step (isolation = "vm"): chroot isolation needs
# no daemon, and the overlay driver works on the step's own ext4 scratch disk. vfs, which needs
# nothing, copies every layer whole, so an image FROM the multi-GB CI builder or the bootc base
# filled the step's memory and disk.
set -euo pipefail
. "$(dirname -- "${BASH_SOURCE[0]}")/build-lib.sh"
context=${1:?usage: oci-build.sh CONTEXT CONTAINERFILE OUT [buildah args]}
containerfile=${2:?}
out=${3:?}
shift 3
store=$scratch/buildah
driver=${TILO_BUILDAH_DRIVER:-overlay}
export STORAGE_DRIVER=$driver BUILDAH_ISOLATION=chroot
# The image's own storage.conf names an additional image store under its read-only root.
mkdir -p "$store"
printf '[storage]\ndriver = "%s"\n' "$driver" > "$store/storage.conf"
export CONTAINERS_STORAGE_CONF=$store/storage.conf
b() { buildah --root "$store/root" --runroot "$store/run" "$@"; }
mkdir -p "$out"
# The commit's time keeps the image the same when its inputs are: what a signing check
# compares is then the build, not the time it ran. Where the check gives SOURCE_DATE_EPOCH, it is
# the time of the newest commit that changed a file the image is built from (source-date.sh), so
# a commit that changes none of them builds the same image again; else it is HEAD's. It dates
# every file in the image too, and not 0: a web server names no ETag or Last-Modified for a file
# dated 0 or 1 (Caddy does not), and one dated alike across releases would be told apart by its
# size alone.
timestamp=${SOURCE_DATE_EPOCH:-$(git -C "$(dirname -- "${BASH_SOURCE[0]}")" log -1 --format=%ct HEAD)}
[[ $timestamp =~ ^[0-9]+$ && $timestamp -gt 1 ]] || die "no commit time to date the image by: $timestamp"
# buildah refuses --timestamp beside a SOURCE_DATE_EPOCH in its environment.
unset SOURCE_DATE_EPOCH
# No layer per instruction unless the check asks (TILO_OCI_LAYERS=1): nothing here caches a build
# by buildah's layers, and a single layer keeps an image from being pulled in many requests. The
# RPM snapshot asks, because its last instruction copies only the repository metadata, and every
# consumer reads that small layer instead of the multi-GB package ones.
layers=${TILO_OCI_LAYERS:-false}
b build --layers="$layers" --timestamp "$timestamp" --format oci -f "$containerfile" -t localhost/publish:build "$@" "$context"
# Optional single-file extraction directly from the built image (format
# `/path/in/image:/host/dest`), avoiding a redundant multi-GB oci-archive pull
# when the caller needs metadata such as `/usr/share/tilo-vm/base.json`.
if [[ -n ${TILO_OCI_EXTRACT:-} ]]; then
  extract_src=${TILO_OCI_EXTRACT%%:*}
  extract_dst=${TILO_OCI_EXTRACT#*:}
  extract_ctr=$(b from -q localhost/publish:build)
  trap 'b rm "$extract_ctr" >/dev/null 2>&1 || true' EXIT
  cp "$(b mount "$extract_ctr")$extract_src" "$extract_dst"
  b rm "$extract_ctr" >/dev/null
  trap - EXIT
fi
rm -f "$out/image.oci.tar"
# The archive is what the checks that need this one are handed, and t keys them by its bytes
# as much as by the image: buildah's oci-archive carries the time of the copy, so one image
# left a different archive in every build and every dependant ran again. Push the layout it
# writes instead and pack that, as rpms-build.sh packs its snapshot: the same names, in the
# same order, with the same times, so the same image is the same archive.
layout=$scratch/oci-layout
rm -rf "$layout"
mkdir -p "$layout"
push_args=(--compression-format gzip --force-compression)
if [[ -n ${TILO_OCI_COMPRESSION_LEVEL:-} ]]; then
  push_args+=(--compression-level "$TILO_OCI_COMPRESSION_LEVEL")
fi
b push "${push_args[@]}" localhost/publish:build "oci:$layout"
tar -C "$layout" --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner --format=gnu \
  --mode=u=rwX,go=rX -cf "$out/image.oci.tar" oci-layout index.json blobs
rm -rf "$layout"
archive_digest "$out/image.oci.tar" > "$out/digest"
[[ $(cat "$out/digest") =~ ^sha256:[0-9a-f]{64}$ ]] || die 'no manifest digest in the archive'
printf 'built %s\n' "$(cat "$out/digest")"
