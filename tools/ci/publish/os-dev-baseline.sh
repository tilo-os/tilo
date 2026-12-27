#!/usr/bin/env bash
# Resolve the previous development disk before booking a native KVM worker.
# A version can be published for just one architecture. Only a 404 means
# this version can be skipped; a broken registry must not select an older disk.
set -euo pipefail
arch=${1:?architecture}
out=${2:?manifest path}
packages=https://code.tilo.so/api/packages/tilo/generic/tilo-vm-disk
# Forgejo's name search also returns board and candidate packages. A
# whole page can contain only those. Sort the matching versions globally.
list_versions() {
  local api page body count
  api='https://code.tilo.so/api/v1/packages/tilo?type=generic&q=tilo-vm-disk&limit=50'
  for ((page = 1; page <= 100; page++)); do
    body=$(curl -fsS --retry 3 "$api&page=$page") || return 1
    count=$(jq -er 'arrays | length' <<< "$body") || return 1
    jq -c '.[] | select(.name == "tilo-vm-disk" and (.version | test("^main-[0-9a-f]{7}-ci$")))
           | {version, created_at}' <<< "$body" || return 1
    (( count == 50 )) || return 0
  done
  echo "too many package pages at $api" >&2
  return 1
}
tags=$(list_versions | jq -sr 'unique_by(.version) | sort_by(.created_at) | reverse | .[].version')
mkdir -p "$(dirname "$out")"
while read -r tag; do
  [[ -n $tag ]] || continue
  url="$packages/$tag/tilo-vm-disk-$arch.json"
  status=$(curl -sS --retry 3 -o "$out" -w '%{http_code}' "$url")
  case $status in
    404) continue ;;
    200) ;;
    *) echo "$url returned HTTP $status" >&2; exit 1 ;;
  esac
  jq -e --arg arch "$arch" --arg tag "$tag" --arg base "$packages/$tag" '
    .arch == $arch and .tag == $tag and
    ([.disks[] | select(.format == "qcow2")] |
      length == 1 and .[0].arch == $arch and
      .[0].url == "\($base)/tilo-vm-\($tag)-\($arch).qcow2" and
      (.[0].sha256 | test("^[0-9a-f]{64}$")))
  ' "$out" >/dev/null || { echo "invalid disk manifest at $url" >&2; exit 1; }
  echo "updating from $tag on $arch"
  exit 0
done <<< "$tags"
echo "no published main disk for $arch; publish-os-dev-disk-$arch needs os-acceptance-$arch to pass first" >&2
exit 1
