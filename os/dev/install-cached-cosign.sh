#!/usr/bin/env bash
# Install the reviewed Cosign binary from the persistent, checksum-verified
# external-input cache, which cache-github-assets.sh fills (in t, the
# signing-tools check's outputs, with TILO_ASSET_OFFLINE=1).
set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd -- "$script_dir/../.." && pwd)"
arch="$(uname -m)"
if [ "${1:-}" = --guest ]; then
  arch=${2:?guest architecture is required}
  destination=${3:?guest binary path is required}
  export TILO_ASSET_OFFLINE=1
else
  : "${RUNNER_TEMP:?RUNNER_TEMP is required}"
  : "${GITHUB_PATH:?GITHUB_PATH is required}"
fi
case "$arch" in
  x86_64|amd64) asset=cosign-v2.5.2-linux-amd64 ;;
  aarch64|arm64) asset=cosign-v2.5.2-linux-arm64 ;;
  *)
    printf 'unsupported Cosign architecture: %s\n' "$arch" >&2
    exit 1
    ;;
esac

cache_dir="${TILO_GITHUB_ASSET_CACHE:-$repo/os/external-assets/cache}"
TILO_GITHUB_ASSET_CACHE="$cache_dir" "$script_dir/cache-github-assets.sh" "$asset"

if [ "${1:-}" = --guest ]; then
  # A guest may run on another CPU. Check the copied binary without executing it here.
  [[ -f "$cache_dir/$asset" && ! -L "$cache_dir/$asset" ]] || exit 1
  expected=$(awk -F '\t' -v asset="$asset" '$2 == asset {print $1}' "$repo/os/external-assets/github-assets.tsv")
  [[ $expected =~ ^[0-9a-f]{64}$ ]] || exit 1
  install -Dm0755 "$cache_dir/$asset" "$destination"
  printf '%s  %s\n' "$expected" "$destination" | sha256sum --check --strict --quiet -
  exit 0
fi

tool_dir="$RUNNER_TEMP/tilo-cosign-tools"
mkdir -p "$tool_dir"
install -m 0755 "$cache_dir/$asset" "$tool_dir/cosign"
printf '%s\n' "$tool_dir" >> "$GITHUB_PATH"
"$tool_dir/cosign" version
