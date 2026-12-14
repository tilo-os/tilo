#!/usr/bin/env bash
# Sign the release medium's payload with the release key, in a keyring that exists only for this
# step, into the directory the release gathers a tag's media from.
#
#   sign-medium.sh <arch> <medium-dir> <out> <catalog-dir>
#
# TILO_LINUX_SIGNING_KEY_ASC: the armored secret key (a t secret).
# TILO_LINUX_EXPECTED_FINGERPRINT: the release key's full fingerprint.
#
# The medium's own bytes are checked against the digest the medium check wrote before anything is
# signed, and nothing unsigned is copied: OUT holds the payload, that digest, and the payload's detached signature.
set -euo pipefail

arch="${1:?x86_64 or aarch64}"
medium="${2:?the medium/imager-<arch> output}"
out="${3:?output directory}"
repo="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd -P)"
: "${TILO_LINUX_SIGNING_KEY_ASC:?the release key is not configured for this check}"
: "${TILO_LINUX_EXPECTED_FINGERPRINT:?the release key fingerprint is not configured for this check}"

name="tilo-installer-linux-$arch.img.zst"
catalog_root="${4:?merged release catalog directory}"
(cd "$medium" && sha256sum --check --strict --quiet "$name.sha256")

GNUPGHOME="$(mktemp -d)"
export GNUPGHOME
trap 'gpgconf --kill all >/dev/null 2>&1 || true; rm -rf -- "$GNUPGHOME"' EXIT
printf '%s\n' "$TILO_LINUX_SIGNING_KEY_ASC" | gpg --batch --quiet --import
export TILO_LINUX_SIGNING_KEY="$TILO_LINUX_EXPECTED_FINGERPRINT"

rm -rf "$out" && mkdir -p "$out"
cp -- "$medium/$name" "$medium/$name.sha256" "$out/"
# All hosts embed the same catalog. Check this architecture against it before
# signing, and ship one signed copy alongside the two media.
bash "$repo/apps/imager/packaging/sign-installer-release.sh" "$catalog_root" "$out" "$arch" "$out"
if [ "$arch" = x86_64 ]; then
  catalog="$(python3 "$repo/apps/imager/packaging/release-catalog.py" "$catalog_root")"
  cp -- "$catalog" "$catalog.sha256" "$out/"
fi
printf 'signed %s for %s\n' "$name" "$arch"
