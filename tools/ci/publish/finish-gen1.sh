#!/usr/bin/env bash
# One-shot recovery of the signed index from vos-2026.12.21.2. No signing keys.
set -euo pipefail
. tools/ci/publish/lib.sh
out=/target/publish/os-release/index
repo=registry.tilo.so/tilo/tilo
mkdir -p "$out"
printf '%s' "$T_INPUT_BUNDLE" | base64 -d > "$scratch/index.tar"
echo "db79dc785cf2f1f6edc5c0f218355bfca7f1708a4312f7c9529e19065a979e0f  $scratch/index.tar" | sha256sum -c -
tar --no-same-owner -xf "$scratch/index.tar" -C "$out"
digest=$(cat "$out/digest")
[[ $(cat "$out/payload.json") == "$(signing_payload "$repo" "$digest")" ]]
use_cosign
cosign verify-blob --key keys/cosign.pub --bundle "$out/bundle.json" "$out/payload.json"
for arch in x86_64 aarch64; do
  skopeo inspect --raw "docker://$repo:gen1-$arch" > "$scratch/child"
  child=sha256:$(sha256sum < "$scratch/child" | cut -d' ' -f1)
  grep -Fq "$child" "$out/oci/blobs/sha256/${digest#sha256:}"
  cosign verify --key keys/cosign.pub "$repo@$child" >/dev/null
  cosign verify-attestation --key keys/cosign.pub --type slsaprovenance1 "$repo@$child" >/dev/null
done
skopeo copy --multi-arch=index-only --preserve-digests "oci:$out/oci" "oci:$scratch/test:gen1"
[[ sha256:$(skopeo inspect --raw "oci:$scratch/test:gen1" | sha256sum | cut -d' ' -f1) == "$digest" ]]
if [[ ${T_REF:-} != tag:vos-2026.12.21.2-index ]]; then
  echo "Verified $digest locally"
  exit 0
fi
for tag in gen1 latest; do
  if skopeo inspect --raw "docker://$repo:$tag" > /dev/null 2>"$scratch/error"; then
    die "$tag already exists"
  fi
  grep -Eqi '(manifest|name)[ _]unknown' "$scratch/error" || die "cannot confirm $tag is absent"
done
TILO_PUBLISH_INDEX_ONLY=1 bash tools/ci/publish/oci-publish.sh release "$repo" "$out" once:gen1 latest
