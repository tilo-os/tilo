#!/usr/bin/env bash
# os-dev-baseline has checked the tag, architecture, package URL and digest format.
set -euo pipefail
arch=${1:?architecture}
disk=${2:?destination}
manifest=/target/publish/os-dev-baseline/$arch.json
jq -er '"Published \(.arch) disk: \(.tag) (\(.sourceRevision), \(.imageDigest))"' "$manifest"
read -r url sha256 < <(jq -er '.disks[] | select(.format == "qcow2") | "\(.url) \(.sha256)"' "$manifest")
curl -fsSL --retry 3 -o "$disk" -w 'downloaded %{size_download} bytes in %{time_total}s\n' "$url"
if [[ $(sha256sum "$disk" | cut -d' ' -f1) != "$sha256" ]]; then
  echo "$url is not the disk its manifest names" >&2
  exit 1
fi
