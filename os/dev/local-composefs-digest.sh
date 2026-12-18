#!/usr/bin/env bash
# Read the same immutable local image with the same bootc as disk installation.
set -euo pipefail
id=${1:?usage: local-composefs-digest.sh IMAGE_ID}
[[ $id =~ ^(sha256:)?[0-9a-f]{64}$ ]] || { echo "expected a local image ID" >&2; exit 1; }

# The scratch composefs repository needs O_TMPFILE. Neither an overlay root
# nor a virtiofs build directory guarantees it. Use the local store's disk.
store=$(podman info --format '{{.Store.GraphRoot}}')
[[ $store == /* && $store != / ]] || { echo "invalid Podman storage root" >&2; exit 1; }
scratch=$(mktemp -d "$(dirname -- "$store")/tilo-composefs-digest.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
digest=$(podman run --rm --pull=never --privileged --network=none --security-opt label=disable \
    -v "$store:/var/lib/containers/storage" -v "$scratch:/var/tmp" \
    --entrypoint /usr/bin/bootc "$id" container compute-composefs-digest-from-storage "$id")
[[ $digest =~ ^[0-9a-f]{128}$ ]] || { echo "invalid bootc composefs digest for $id" >&2; exit 1; }
printf '%s\n' "$digest"
