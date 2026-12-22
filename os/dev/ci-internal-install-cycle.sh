#!/usr/bin/env bash
# Entry point for the USB-free installation VM round trip, run by t's
# development and tagged release checks.
#
#   ./os/dev/ci-internal-install-cycle.sh INSTALLER_DISK OUT_DIR
#   ./os/dev/ci-internal-install-cycle.sh --rehearsal EXPORT_DIR OUT_DIR IMAGER RETAINED_DIR
#   ./os/dev/ci-internal-install-cycle.sh --development EXPORT_DIR OUT_DIR IMAGER RETAINED_DIR
#
#   ./os/dev/ci-internal-install-cycle.sh EXPORT_DIR OUT_DIR SIGNED_PACKAGES [RETAINED_DIR]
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
if [[ ${1:-} == --development || ${1:-} == --rehearsal ]]; then
  [[ ${T_REF:-} != tag:* ]] || die "test executables require a branch"
  [[ $# == 5 ]] || die "expected $1 EXPORT_DIR OUT_DIR IMAGER RETAINED_DIR"
  mode=${1#--}
  shift
elif [[ $# == 3 || $# == 4 ]]; then
  mode=package
elif [[ $# == 2 ]]; then
  mode=disk
else
  sed -n '2,21p' "$0" >&2
  exit 2
fi
input="$1" out="$2"
export TILO_VM_ARCH="${TILO_VM_ARCH:-$(uname -m)}"
arch=$TILO_VM_ARCH
source "$repo/os/dev/fedora-cloud-base.sh"
FEDORA_URL=${FEDORA_URL:-$default_fedora_url}
FEDORA_SHA256=${FEDORA_SHA256:-$default_fedora_sha256}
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
  [[ $mode == package ]] && [ "$tag" = "${T_REF#tag:}" ] && [ "$scenario" = all ] \
    || die "a release must exercise the packaged Imager and all scenarios for its tag"
fi
cycle_options=()
retained=
if [[ $mode == development || $mode == rehearsal ]]; then
  if [[ $mode == development ]]; then cycle_options=(--install-proof); fi
  retained=$4
  export_dir="$input"
  imager="$3"
  [[ -x $imager ]] || die "missing test Imager: $imager"
elif [[ $mode == package ]]; then
  export_dir="$input"
  cycle_options=(--require-guided)
  packages="$3"
  retained=${4:-}
  base=tilo-imager-linux-$arch
  manifest="$export_dir/bundle/tilo-internal-installer-$arch.json"
  jq -e --arg tag "$tag" --arg arch "$arch" \
    '.release_id == $tag and .architecture == $arch' "$manifest" >/dev/null || die "wrong release bundle"
  checksum=$(cd "$packages" && sha256sum "$base.tar.gz")
  [[ $checksum == "$(<"$packages/$base.tar.gz.sha256")" ]] || die "wrong package checksum"
  [ -s "$packages/$base.tar.gz.asc" ] || die "missing package signature"
else
  [ -f "$input" ] || die "installer disk not found: $input"
fi

mkdir -p "$out" "$storage_root"
work=$(mktemp -d /var/tmp/ic.XXXXXXXX)
cleanup() {
  rm -rf -- "$work"
  if [[ -n ${scratch:-} ]]; then rm -rf -- "$scratch"; fi
  if [[ -n ${temporary_export:-} ]]; then
    rm -f -- "$temporary_export"/bundle/*.img
  fi
}
temporary_export=
scratch=
trap cleanup EXIT
# Keep the firmware variables off the small /run mount, especially on ARM.
# vm.sh derives and validates its private directory from this root and the cycle.
export XDG_RUNTIME_DIR=$work
unset TILO_RUN TILO_CYCLE_DIR
# Both native CI jobs bring a prepared disk and VM tools. Standalone
# runs can still bootstrap them from the pinned Fedora image.
if [[ -z $retained ]]; then
  bash "$repo/tools/ci/install-packages.sh" \
    "$repo/tools/ci/packages/os-vm.txt" "$repo/tools/ci/packages/qemu-$arch.txt" \
    "$repo/tools/ci/packages/installer-cycle.txt" >/dev/null
fi
if [[ $mode == package || $mode == disk ]]; then
  imager="$work/imager"
  if [[ $mode == package ]]; then
    # Extract only the executable. Its embedded manifest digest is checked by
    # test-internal-install-cycle.sh before it is copied into the retained OS.
    tar -xOzf "$packages/$base.tar.gz" "$base/tilo-imager-bin" >"$imager"
    chmod 0755 "$imager"
    printf '%s\n' "$checksum" >"$out/package.sha256"
  else
    export_dir="$out/export"
    rm -rf "$export_dir"
    temporary_export=$export_dir
    "$repo/os/dev/export-internal-bundle.sh" "$input" "$arch" "$tag" "$export_dir"
    "$repo/os/dev/build-internal-cycle-imager.sh" "$export_dir" "$tag" "$imager"
  fi
fi
if [[ -z $retained ]]; then
  retained="$work/retained"
  bash "$repo/os/dev/prepare-server-plan-retained.sh" --out "$retained" \
    --fedora-url "$FEDORA_URL" --fedora-sha256 "$FEDORA_SHA256"
fi
failed=()
port="${TILO_INTERNAL_CYCLE_FIRST_SSH_PORT:-22220}"
for name in "${scenarios[@]}"; do
  # A completed run leaves the evidence, never its temporary disk or SSH key.
  scratch=$(mktemp -d "$storage_root/$name.XXXXXXXX")
  port=$((port + 1))
  if ! TILO_VM_CYCLE="internal-$run_id-$name" TILO_SSH_PORT="$port" \
      TILO_INTERNAL_CYCLE_STORAGE="$scratch" \
      "$repo/os/dev/test-internal-install-cycle.sh" \
        --prepared-dir "$retained" --fedora-sha256 "$FEDORA_SHA256" \
        --bundle-dir "$export_dir" --imager "$imager" --release-tag "$tag" \
        --scenario "$name" --graphics software "${cycle_options[@]}" --out "$out/$name"; then
    failed+=("$name")
  fi
  rm -rf -- "$scratch"
  scratch=
done
[ "${#failed[@]}" -eq 0 ] || die "failed scenarios: ${failed[*]}"
printf 'internal install cycle passed: %s\n' "${scenarios[*]}"
