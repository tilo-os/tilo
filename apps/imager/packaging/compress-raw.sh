#!/usr/bin/env bash
# Print the digest of the bytes a writer will receive. Check the archive
# against the original disk without allocating a second expanded image.
set -euo pipefail
raw=${1:?missing raw image}
archive=${2:?missing destination archive}
shift 2
expected=$(sha256sum "$raw" | cut -d' ' -f1)
zstd "$@" --sparse -f "$raw" -o "$archive"
expanded=$(zstd --decompress --stdout -- "$archive" | sha256sum | cut -d' ' -f1)
if [[ $expanded != "$expected" ]]; then
  printf 'expanded bytes do not match the frozen raw image\n' >&2
  exit 1
fi
printf '%s\n' "$expected"
