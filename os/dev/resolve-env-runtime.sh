#!/usr/bin/env bash
# Resolve this checkout's env-runtime environment image by fingerprint.
#
# The fingerprint is the SHA-256 of os/Containerfile.env-runtime (its package
# list and version are the whole definition of a runtime) followed by the
# line `package-format <N>`, the package format its .tapp is packed in. Every
# tool image is bound to one exact runtime, so a runtime changes only when one
# of the two does. Looks up registry.tilo.so/tilo/env-runtime:set-<fingerprint>,
# checks its Cosign signature against keys/cosign.pub, and prints the
# digest-pinned reference.
#
#   resolve-env-runtime.sh           print registry.../env-runtime@sha256:...
#   resolve-env-runtime.sh --release also require both Linux platforms (needs jq)
#   resolve-env-runtime.sh --exists  exit 0 if the tag resolves, 1 if it does
#                                    not exist, 3 if the registry failed
#   resolve-env-runtime.sh --tag     print set-<fingerprint> only
#   resolve-env-runtime.sh --version print the runtime's package version
#
# Needs: cosign, and skopeo or python3. Registry read access for the tag.
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
definition="$repo/os/Containerfile.env-runtime"

mode=resolve
case "${1:-}" in
  "") ;;
  --exists) mode=exists ;;
  --release) mode=release ;;
  --tag) mode=tag ;;
  --version) mode=version ;;
  -h|--help)
    sed -n '2,19p' "$0"
    exit 0
    ;;
  *)
    printf 'resolve-env-runtime: unknown option %s\n' "$1" >&2
    exit 2
    ;;
esac

if [ "$mode" = version ]; then
  version="$(sed -n 's/^# env-runtime-version: \([0-9][0-9.]*\)$/\1/p' "$definition")"
  [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] \
    || { printf 'resolve-env-runtime: %s names no env-runtime-version\n' "$definition" >&2; exit 1; }
  printf '%s\n' "$version"
  exit 0
fi

# Readers can install older packages, but a new writer changes the signed
# package ids that the tool catalog and runtime must agree on.
format_source="$repo/crates/core/registry-types/src/lib.rs"
package_format="$(sed -n 's/^pub const PACKAGE_FORMAT_VERSION: u32 = \([0-9][0-9]*\);$/\1/p' "$format_source")"
[[ "$package_format" =~ ^[0-9]+$ ]] \
  || { printf 'resolve-env-runtime: %s names no PACKAGE_FORMAT_VERSION\n' "$format_source" >&2; exit 1; }
fingerprint="$({ cat "$definition"; printf 'package-format %s\n' "$package_format"; } | sha256sum | cut -d' ' -f1)"
tag="set-$fingerprint"
tagged="registry.tilo.so/tilo/env-runtime:$tag"

if [ "$mode" = tag ]; then
  printf '%s\n' "$tag"
  exit 0
fi

# Hash the exact bytes inspected below. A platform-specific inspect would
# select the builder's architecture before we could check the whole index.
manifest_raw() {
  if command -v skopeo >/dev/null; then
    skopeo inspect --raw "docker://$1"
  else
    python3 "$repo/os/dev/registry-manifest.py" raw "$1"
  fi
}

work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
err="$work/error"
# Exit 1: the tag does not exist. Exit 3: the registry could not be asked,
# which says nothing about the tag.
if ! manifest_raw "$tagged" > "$work/manifest" 2>"$err"; then
  if grep -qE 'manifest unknown|name unknown|not found' "$err"; then
    printf 'resolve-env-runtime: no published env-runtime for %s. Check release-env-runtime and sign-env-runtime.\n' "$tagged" >&2
    exit 1
  fi
  printf 'resolve-env-runtime: could not look up %s: %s\n' "$tagged" "$(tail -n 1 "$err")" >&2
  exit 3
fi
digest="sha256:$(sha256sum < "$work/manifest" | cut -d' ' -f1)"
ref="registry.tilo.so/tilo/env-runtime@$digest"

if [ "$mode" = exists ]; then
  exit 0
fi

command -v cosign >/dev/null \
  || { printf 'resolve-env-runtime: cosign is required\n' >&2; exit 1; }
cosign verify --key "$repo/keys/cosign.pub" "$ref" >/dev/null \
  || { printf 'resolve-env-runtime: signature does not verify for %s\n' "$ref" >&2; exit 1; }

if [ "$mode" = release ]; then
  jq -e '
    .schemaVersion == 2 and
    ([.manifests[].platform | select(.os == "linux") | .architecture] | sort == ["amd64", "arm64"]) and
    all(.manifests[]; (.size | type == "number" and . > 0) and (.digest | test("^sha256:[0-9a-f]{64}$")))
  ' "$work/manifest" >/dev/null || {
    printf 'resolve-env-runtime: %s must contain one linux/amd64 and one linux/arm64 runtime\n' "$ref" >&2
    exit 1
  }
fi

printf '%s\n' "$ref"
if [ -n "${GITHUB_OUTPUT:-}" ]; then
  {
    printf 'env_runtime_ref=%s\n' "$ref"
    printf 'tag=%s\n' "$tag"
  } >> "$GITHUB_OUTPUT"
fi
