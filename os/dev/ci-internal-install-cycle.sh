#!/usr/bin/env bash
# Entry point for the USB-free installation VM round trip, run by t's
# development and tagged release checks.
#
#   ./os/dev/ci-internal-install-cycle.sh INSTALLER_DISK OUT_DIR
#
#   ./os/dev/ci-internal-install-cycle.sh EXPORT_DIR OUT_DIR SIGNED_PACKAGES
#
# Environment (all required unless noted):
#   FEDORA_URL, FEDORA_SHA256        optional Fedora Cloud Base pin overrides
#   TILO_INTERNAL_CYCLE_RELEASE_TAG  imager-vMAJOR.MINOR.PATCH for the test bundle
#   SCENARIO                         all (default) or one scenario name
#   TILO_INTERNAL_CYCLE_STORAGE_ROOT VM storage root (default /var/tmp/...)
#   TILO_INTERNAL_CYCLE_RUN_ID       unique per run (default: $$)
#
# A release uses the actual packaged Imager and prebuilt bundle. A development
# run can start from the installer disk alone. In that case, export
# the bundle from INSTALLER_DISK, build the test imager whose compiled-in catalog
# names it (os/dev/build-internal-cycle-imager.sh), then run each scenario of
# os/dev/test-internal-install-cycle.sh into OUT_DIR/<scenario>. Every scenario
# runs; any failure fails the job.
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
die() { printf 'ci-internal-install-cycle: %s\n' "$*" >&2; exit 1; }
[ "$#" -eq 2 ] || [ "$#" -eq 3 ] || { sed -n '2,20p' "$0" >&2; exit 2; }
input="$1" out="$2"
FEDORA_URL="${FEDORA_URL:-https://download.fedoraproject.org/pub/fedora/linux/releases/44/Cloud/x86_64/images/Fedora-Cloud-Base-Generic-44-1.7.x86_64.qcow2}"
FEDORA_SHA256="${FEDORA_SHA256:-28680fe5b371a5a82ebf43a31926e086a168e59949d03969c5093e7071f90b7f}"
[[ "${FEDORA_URL:-}" == https://* ]] || die "FEDORA_URL must pin the Fedora Cloud Base image (https)"
[[ "${FEDORA_SHA256:-}" =~ ^[0-9a-f]{64}$ ]] || die "FEDORA_SHA256 must pin the Fedora Cloud Base image"
tag="${TILO_INTERNAL_CYCLE_RELEASE_TAG:?set TILO_INTERNAL_CYCLE_RELEASE_TAG}"
scenario="${SCENARIO:-all}"
run_id="${TILO_INTERNAL_CYCLE_RUN_ID:-$$}"
storage_root="${TILO_INTERNAL_CYCLE_STORAGE_ROOT:-/var/tmp/tilo-internal-cycle-$run_id}"
case "$scenario" in
  all) scenarios=(boot-next-busy remove interrupt-resume round-trip) ;;
  round-trip|interrupt-resume|remove|boot-next-busy) scenarios=("$scenario") ;;
  *) die "unknown scenario: $scenario" ;;
esac

if [[ ${T_REF:-} == tag:imager-v* ]]; then
  [ "$#" -eq 3 ] && [ "$tag" = "${T_REF#tag:}" ] && [ "$scenario" = all ] \
    || die "a release must exercise the packaged Imager and all scenarios for its tag"
fi
if [ "$#" -eq 3 ]; then
  export_dir="$input"
  packages="$3"
  base=tilo-imager-linux-x86_64
  manifest="$export_dir/bundle/tilo-internal-installer-x86_64.json"
  [ "$(jq -er .release_id "$manifest")" = "$tag" ] || die "wrong release bundle"
  (cd "$packages" && sha256sum --check --strict --quiet "$base.tar.gz.sha256")
  [ -s "$packages/$base.tar.gz.asc" ] || die "missing package signature"
else
  [ -f "$input" ] || die "installer disk not found: $input"
fi

# QEMU, its firmware and the tools the guest is driven with, where the job's image
# lacks them: the same lists the other VM checks install from.
bash "$repo/tools/ci/install-packages.sh" \
  "$repo/tools/ci/packages/os-vm.txt" "$repo/tools/ci/packages/qemu-x86_64.txt" \
  "$repo/tools/ci/packages/installer-cycle.txt" >/dev/null

mkdir -p "$out" "$storage_root"
imager="$storage_root/imager"
rm -f "$imager"
if [ "$#" -eq 3 ]; then
  # Extract only the executable. Its embedded manifest digest is checked by
  # test-internal-install-cycle.sh before it is copied into the retained OS.
  tar -xOzf "$packages/$base.tar.gz" "$base/tilo-imager-bin" >"$imager"
  chmod 0755 "$imager"
  sha256sum "$packages/$base.tar.gz" >"$out/package.sha256"
else
  export_dir="$out/export"
  rm -rf "$export_dir"
  # Never remove inputs from the release check's read-only bundle.
  trap 'rm -f -- "$export_dir"/bundle/*.img' EXIT
  "$repo/os/dev/export-internal-bundle.sh" "$input" x86_64 "$tag" "$export_dir"
  "$repo/os/dev/build-internal-cycle-imager.sh" "$export_dir" "$tag" "$imager"
fi

failed=()
port="${TILO_INTERNAL_CYCLE_FIRST_SSH_PORT:-22220}"
for name in "${scenarios[@]}"; do
  port=$((port + 1))
  if ! TILO_VM_CYCLE="internal-$run_id-$name" TILO_SSH_PORT="$port" \
      TILO_INTERNAL_CYCLE_STORAGE="$storage_root/$name" \
      "$repo/os/dev/test-internal-install-cycle.sh" \
        --fedora-url "$FEDORA_URL" --fedora-sha256 "$FEDORA_SHA256" \
        --bundle-dir "$export_dir" --imager "$imager" --release-tag "$tag" \
        --scenario "$name" --graphics software --out "$out/$name"; then
    failed+=("$name")
  fi
done
[ "${#failed[@]}" -eq 0 ] || die "failed scenarios: ${failed[*]}"
printf 'internal install cycle passed: %s\n' "${scenarios[*]}"
