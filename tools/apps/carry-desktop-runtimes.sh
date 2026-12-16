#!/usr/bin/env bash
# Stage the two packages installed on first start by a desktop daemon. The
# language runtime has already been assembled and audited for this platform.
set -euo pipefail
platform=$1 daemon=$2 language=$3 version=$4 identity=$5 tools=$6 out=$7
case "$platform" in
  macos) arch=aarch64+x86_64 ;;
  windows) arch=x86_64 ;;
  *) printf 'unsupported desktop package platform %s\n' "$platform" >&2; exit 1 ;;
esac

release="${TILO_RUNTIME_RELEASE:-2026.07}"
[[ $release =~ ^[0-9A-Za-z][0-9A-Za-z._-]*$ ]] \
  || { printf 'unexpected runtime release %s\n' "$release" >&2; exit 1; }
work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
mkdir -p "$out"

# The store verifies the root in each file name as well as the signature.
carry() {
  local bundle=$1 package=$2 name=$3 root
  tools/apps/pack-runtime-package.sh "$bundle" "$package" "$name" "$version" \
    "$identity" "$tools" "$work/$package" "$platform" >/dev/null
  local whole=("$work/$package"/whole-*.tapp)
  [ "${#whole[@]}" = 1 ] && [ -f "${whole[0]}" ] \
    || { printf 'expected one whole package for %s\n' "$package" >&2; exit 1; }
  root="$("$tools/tilo-app-package" inspect "${whole[0]}" | sed -n 's/^package-id: tapp://p')"
  [[ "$root" =~ ^[0-9a-f]{64}$ ]] || { printf 'unexpected runtime package id %s\n' "$root" >&2; exit 1; }
  install -m 0644 "${whole[0]}" "$out/$root.tapp"
}

"$tools/tilo-runtime-bundle" build --binaries-only --version "$release" \
  --arch "$arch" --identity "$identity" --include-bin "$daemon" --out "$work/native" >/dev/null
carry "$work/native" so.tilo.runtime "Tilo runtime"
carry "$language" so.tilo.runtime.tilolang "tilolang runtime"
