#!/usr/bin/env bash
# Static and executable checks for the OS release boundary scripts. These are
# cheap enough for ordinary CI.
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
provenance="$repo/os/dev/release-provenance.sh"
freshness="$repo/os/dev/release-freshness.sh"
fail=0
ok() { printf 'ok    %s\n' "$*"; }
bad() { printf 'FAIL  %s\n' "$*" >&2; fail=1; }

grep -Fq 'mapfile -t reproducible < <(podman_epoch_args "$SOURCE_DATE_EPOCH" "${podman_args[@]}")' "$repo/os/dev/reseal-image.sh" \
  && grep -Fq -- "printf '%s\\n' --source-date-epoch \"\$epoch\" --rewrite-timestamp" "$repo/os/dev/_common.sh" \
  && grep -Fq -- "printf '%s\\n' --timestamp \"\$epoch\"" "$repo/os/dev/_common.sh" \
  && ok 'resealing clamps timestamps to SOURCE_DATE_EPOCH' \
  || bad 'resealing keeps build-time timestamps'

grep -Fq '604800' "$freshness" \
  && ok 'release freshness statements are bounded to seven days' \
  || bad 'release freshness is unbounded'

grep -Fq 'COSIGN_KEY_REF must name a non-exportable KMS/HSM key' "$repo/os/dev/configure-cosign-kms.sh" \
  && ok 'release signing requires a non-exportable KMS/HSM key' \
  || bad 'release signing still accepts an exportable private key'

attestation_consumers=(
  "$repo/os/dev/resolve-rpm-snapshot.sh"
  "$repo/os/dev/build-image.sh"
)
attestation_shape_safe=1
for consumer in "${attestation_consumers[@]}"; do
  grep -Fq '[(if type == "array" then .[] else . end) | .payload' "$consumer" \
    || attestation_shape_safe=0
  grep -Fq '[.[].payload' "$consumer" && attestation_shape_safe=0
done
# The kernel's provenance (os/dev/verify-kernel-provenance.sh, which kernel.sh runs before
# publishing) is read in Python: one envelope or an array of them.
grep -Fq 'yield from value if isinstance(value, list) else (value,)' \
  "$repo/os/dev/kernel-build-environment.py" || attestation_shape_safe=0
encoded_predicate="$(printf '%s' '{"predicate":{"shapeSafe":true}}' | base64 -w0)"
for envelope in \
  "{\"payload\":\"$encoded_predicate\"}" \
  "[{\"payload\":\"$encoded_predicate\"}]"; do
  printf '%s' "$envelope" | jq -e '
    [(if type == "array" then .[] else . end) | .payload | @base64d | fromjson | .predicate]
    == [{"shapeSafe":true}]
  ' >/dev/null || attestation_shape_safe=0
done
if [ "$attestation_shape_safe" = 1 ]; then
  ok 'Cosign provenance accepts one verified envelope or an envelope array'
else
  bad 'Cosign provenance assumes only one verify-attestation JSON root shape'
fi

if grep -Fq 'TILO_OFFICIAL_REGISTRY_OWNER_PUBKEY must be a non-placeholder 32-byte hex key' "$repo/os/Containerfile" \
   && grep -Fxq 'ARG TILO_OFFICIAL_REGISTRY_OWNER_PUBKEY' "$repo/os/Containerfile"; then
  ok 'fresh images carry a validated pinned marketplace owner key'
else
  bad 'marketplace trust anchor is missing, placeholder, or not a build input'
fi

grep -Fq 'verify_signed_generation "$current"' "$repo/os/dev/next-generation.sh" \
  && grep -Fq 'latest does not point at signed gen$current' "$repo/os/dev/next-generation.sh" \
  && grep -Fq -- '--type slsaprovenance1' "$repo/os/dev/next-generation.sh" \
  && ok 'generation allocation authenticates provenance and the latest channel' \
  || bad 'generation allocation still trusts registry tags alone'

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
# The generator dates the invocation by its own checkout's HEAD commit, and the
# check runs on a tree with no repository: the generator and the profiles it
# hashes run from a fixture checkout committed at a known time.
checkout="$tmp/checkout"
mkdir -p "$checkout/os/dev" "$checkout/os/hardware"
cp "$provenance" "$checkout/os/dev/release-provenance.sh"
cp -R "$repo/os/hardware/profiles" "$checkout/os/hardware/profiles"
invocation_time=1700000000
git -C "$checkout" init -q
git -C "$checkout" add -A
GIT_AUTHOR_DATE="@$invocation_time +0000" GIT_COMMITTER_DATE="@$invocation_time +0000" \
  git -C "$checkout" -c user.name=fixture -c user.email=fixture@invalid \
  -c commit.gpgsign=false commit -q -m fixture
provenance="$checkout/os/dev/release-provenance.sh"
hex="$(printf 'a%.0s' {1..64})"
if RELEASE_DIGEST="sha256:$hex" TILO_GENERATION=42 SOURCE_DATE_EPOCH=1 \
   BASE_REF="base@sha256:$hex" RPMS_REF="rpms@sha256:$hex" \
   KERNEL_RPMS_REF="kernel@sha256:$hex" TILO_APP_COLLECTION_SHA256="$hex" \
   TILO_DESKTOP_PAYLOAD_SHA256="$hex" TILO_SBOM_SHA256="$hex" \
   SOURCE_REVISION="$hex" \
   "$provenance" "$tmp/provenance.json" \
   && jq -e '.buildDefinition.externalParameters.generation == 42' "$tmp/provenance.json" >/dev/null \
   && jq -e '.buildDefinition.resolvedDependencies[] | select(.uri == "tilo-app-collection:sha256:'"$hex"'")' "$tmp/provenance.json" >/dev/null \
   && jq -e '.buildDefinition.resolvedDependencies[] | select(.uri == "tilo-desktop-payload:sha256:'"$hex"'")' "$tmp/provenance.json" >/dev/null \
   && jq -e '.buildDefinition.internalParameters.expectedReleaseDigest == "sha256:'"$hex"'"' "$tmp/provenance.json" >/dev/null \
   && jq -e '.runDetails.metadata.invocationId == "'"$invocation_time"'"' "$tmp/provenance.json" >/dev/null \
   && jq -e '.runDetails.byproducts[0].uri == "urn:tilo:verification:manifest-digest-equal"' "$tmp/provenance.json" >/dev/null \
   && jq -e '.runDetails.byproducts[] | select(.name == "spdx-sbom" and .uri == "sha256:'"$hex"'")' "$tmp/provenance.json" >/dev/null; then
  ok 'SLSA provenance binds generation, commit time, source inputs, app collection, image and SBOM digests'
else
  bad 'release provenance generator did not produce a bound predicate'
fi

# Run the actual join with two small, distinct OCI archives. The index runs
# without a native target or registry access, exactly as it does in CI.
mkdir -p "$checkout/tools/ci/publish"
cp "$repo"/tools/ci/publish/{os-release.sh,oci-index.py,lib.sh,build-lib.sh} "$checkout/tools/ci/publish/"
cp "$repo"/os/{base,kernel}-snapshot.env "$checkout/os/"
(
  . "$checkout/os/base-snapshot.env"
  . "$checkout/os/kernel-snapshot.env"
  for arch in x86_64 aarch64; do
    case $arch in
      x86_64) platform=amd64 kernel=$KERNEL_RPMS_X86_64_REF epoch=7 ;;
      aarch64) platform=arm64 kernel=$KERNEL_RPMS_AARCH64_REF epoch=11 ;;
    esac
    dir=$tmp/$arch
    mkdir -p "$dir/blobs/sha256"
    config=$(printf '{"architecture":"%s","os":"linux"}' "$platform")
    id=$(printf '%s' "$config" | sha256sum | cut -d' ' -f1)
    printf '%s' "$config" > "$dir/blobs/sha256/$id"
    manifest=$(printf '{"config":{"digest":"sha256:%s"},"layers":[]}' "$id")
    digest=$(printf '%s' "$manifest" | sha256sum | cut -d' ' -f1)
    printf '%s' "$manifest" > "$dir/blobs/sha256/$digest"
    printf '{"manifests":[{"digest":"sha256:%s","size":%s,"mediaType":"application/vnd.oci.image.manifest.v1+json"}]}' \
      "$digest" "${#manifest}" > "$dir/index.json"
    tar -C "$dir" -cf "$dir/image.oci.tar" index.json blobs
    echo 42 > "$dir/generation"
    RELEASE_DIGEST="sha256:$digest" TILO_GENERATION=42 SOURCE_DATE_EPOCH="$epoch" \
      BASE_REF="$BASE_REF" RPMS_REF="registry.tilo.so/tilo/rpms@sha256:$id" \
      KERNEL_RPMS_REF="$kernel" SOURCE_REVISION='{commit}' "$provenance" "$dir/provenance.json"
  done
  join="$checkout/tools/ci/publish/os-release.sh"
  bash "$join" index "$tmp"
  jq -e --slurpfile arm "$tmp/aarch64/provenance.json" --slurpfile x86 "$tmp/x86_64/provenance.json" '
    .buildDefinition as $index
    | $index.internalParameters.sourceDateEpoch == 11
      and ([$index.externalParameters | .children, .kernelInputs, .rpmInputs]
           | all(.[]; (map(.architecture) | sort) == ["aarch64", "x86_64"]))
      and all($index.externalParameters.children[];
        .architecture as $arch
        | (if $arch == "aarch64" then $arm else $x86 end)[0].buildDefinition as $native
        | .digest == $native.internalParameters.expectedReleaseDigest
          and all(($index.externalParameters.rpmInputs + $index.externalParameters.kernelInputs)[]
                  | select(.architecture == $arch); .ref as $ref
                  | any($native.resolvedDependencies[]; .uri == $ref)
                    and any($index.resolvedDependencies[]; .uri == $ref)))
  ' "$tmp/index/provenance.json" >/dev/null
  # Substitute a different, valid archive between installation and inventory.
  mkdir "$tmp/applied"
  cp "$tmp/aarch64/image.oci.tar" "$tmp/applied/"
  jq -r '.manifests[0].digest' "$tmp/x86_64/index.json" > "$tmp/applied/digest"
  echo 7 > "$tmp/applied/epoch"
  if bash "$join" inventory "$(uname -m)" "$tmp/applied" "$tmp/inventory" > "$tmp/error" 2>&1; then
    echo 'inventory accepted a different installed image' >&2
    exit 1
  fi
  grep -Fq 'applied image digest changed' "$tmp/error" || { cat "$tmp/error" >&2; exit 1; }
  ok 'inventory rejects a substituted archive before scanning it'

  jq -r '.manifests[0].digest' "$tmp/aarch64/index.json" > "$tmp/applied/digest"
  if bash "$join" inventory x86_64 "$tmp/applied" "$tmp/inventory" > "$tmp/error" 2>&1; then
    echo 'inventory accepted an ARM image for an x86 release' >&2
    exit 1
  fi
  grep -Fq 'applied image does not target x86_64' "$tmp/error" || { cat "$tmp/error" >&2; exit 1; }
  ok 'inventory checks the installed platform even with a matching archive digest'

  cp "$tmp/aarch64/provenance.json" "$tmp/x86_64/provenance.json"
  if bash "$join" index "$tmp" >/dev/null 2>&1; then
    echo 'index accepted a substituted child predicate' >&2
    exit 1
  fi
)
ok 'the release index binds each architecture to its own child, kernel and RPM snapshot'

if RELEASE_DIGEST="sha256:$hex" TILO_GENERATION=42 SOURCE_DATE_EPOCH=1 \
   BASE_REF='base:latest' RPMS_REF="rpms@sha256:$hex" \
   KERNEL_RPMS_REF="kernel@sha256:$hex" SOURCE_REVISION="$hex" \
   "$provenance" "$tmp/bad.json" >/dev/null 2>&1; then
  bad 'provenance accepted an unpinned build dependency'
else
  ok 'provenance refuses unpinned build dependencies'
fi

firmware="code.tilo.so/tilo/lenovo-firmware@sha256:$hex"
if RELEASE_DIGEST="sha256:$hex" TILO_GENERATION=1 SOURCE_DATE_EPOCH=1 \
   BASE_REF="base@sha256:$hex" RPMS_REF="rpms@sha256:$hex" \
   KERNEL_RPMS_REF="kernel@sha256:$hex" SOURCE_REVISION="$hex" \
   TILO_HARDWARE_PROFILE=lenovo-83ed TILO_RELEASE_ARCHITECTURE=aarch64 \
   TILO_FIRMWARE_CANDIDATE="$firmware" \
   TILO_FIRMWARE_MANIFEST_SHA256="$hex" \
   "$provenance" "$tmp/lenovo-provenance.json" \
   && jq -e --arg firmware "$firmware" --arg manifest "$hex" \
     --arg definition "$(sha256sum "$repo/os/hardware/profiles/lenovo-83ed.json" | cut -d' ' -f1)" '
     .buildDefinition.externalParameters.hardwareProfile == "lenovo-83ed"
     and .buildDefinition.externalParameters.architecture == "aarch64"
     and .buildDefinition.externalParameters.firmwareManifestSha256 == $manifest
     and .buildDefinition.externalParameters.hardwareDefinitionSha256 == $definition
     and any(.buildDefinition.resolvedDependencies[]; .uri == $firmware)
   ' "$tmp/lenovo-provenance.json" >/dev/null \
   && ! (RELEASE_DIGEST="sha256:$hex" TILO_GENERATION=1 SOURCE_DATE_EPOCH=1 \
         BASE_REF="base@sha256:$hex" RPMS_REF="rpms@sha256:$hex" \
         KERNEL_RPMS_REF="kernel@sha256:$hex" SOURCE_REVISION="$hex" \
         TILO_HARDWARE_PROFILE=generic TILO_FIRMWARE_CANDIDATE="$firmware" \
         "$provenance" "$tmp/bad-generic-firmware.json" >/dev/null 2>&1); then
  ok 'Lenovo release provenance binds reviewed firmware and its hardware definition, and generic releases reject firmware'
else
  bad 'Lenovo firmware input is absent from release provenance or can enter a generic release'
fi

laptop_provenance() {
  RELEASE_DIGEST="sha256:$hex" TILO_GENERATION=1 SOURCE_DATE_EPOCH=1 \
    BASE_REF="base@sha256:$hex" RPMS_REF="$2" KERNEL_RPMS_REF="kernel@sha256:$hex" \
    SOURCE_REVISION="${hex:0:40}" TILO_HARDWARE_PROFILE="$1" TILO_RELEASE_ARCHITECTURE=aarch64 \
    "$provenance" "$tmp/$1.json"
}
snapshot="registry.tilo.so/tilo/rpms@sha256:$hex"
for laptop in dell-xps13-9345 lenovo-21n1-lcd lenovo-21n1-oled; do
  if laptop_provenance "$laptop" "$snapshot" \
     && jq -e --arg board "$laptop" --arg snapshot "$snapshot" \
        --arg definition "$(sha256sum "$repo/os/hardware/profiles/$laptop.json" | cut -d' ' -f1)" '
       .buildDefinition | .externalParameters.hardwareProfile == $board
       and .externalParameters.hardwareDefinitionSha256 == $definition
       and .externalParameters.firmwareManifestSha256 == ""
       and any(.resolvedDependencies[]; .uri == $snapshot)
     ' "$tmp/$laptop.json" >/dev/null \
     && ! laptop_provenance "$laptop" "foreign@sha256:$hex" >/dev/null 2>&1 \
     && ! TILO_FIRMWARE_CANDIDATE="$firmware" laptop_provenance "$laptop" "$snapshot" >/dev/null 2>&1; then
    ok "$laptop binds its hardware definition and RPM firmware source"
  else
    bad "$laptop release provenance does not match its firmware source"
  fi
done

fex="registry.tilo.so/tilo/tilo-fex-payload-candidate@sha256:$hex"
guest="registry.tilo.so/tilo/tilo-development-windows-guest@sha256:$(printf 'b%.0s' {1..64})"
if RELEASE_DIGEST="sha256:$hex" TILO_GENERATION=1 SOURCE_DATE_EPOCH=1 \
   BASE_REF="base@sha256:$hex" RPMS_REF="rpms@sha256:$hex" \
   KERNEL_RPMS_REF="kernel@sha256:$hex" SOURCE_REVISION="$hex" \
   TILO_HARDWARE_PROFILE=lenovo-83ed TILO_RELEASE_ARCHITECTURE=aarch64 \
   TILO_FIRMWARE_CANDIDATE="$firmware" TILO_FIRMWARE_MANIFEST_SHA256="$hex" \
   TILO_WINDOWS_PROVIDER_INPUT_CLASS=development-only \
   FEX_PAYLOAD_REF="$fex" WINDOWS_GUEST_REF="$guest" \
   "$provenance" "$tmp/lenovo-windows-provenance.json" \
   && jq -e --arg fex "$fex" --arg guest "$guest" '
     .buildDefinition.externalParameters.windowsProvider == {
       inputClass: "development-only", runtimeAcceptanceVerified: false,
       fexRef: $fex, guestRef: $guest
     }
     and any(.buildDefinition.resolvedDependencies[]; .uri == $fex)
     and any(.buildDefinition.resolvedDependencies[]; .uri == $guest)
   ' "$tmp/lenovo-windows-provenance.json" >/dev/null \
   && ! (RELEASE_DIGEST="sha256:$hex" TILO_GENERATION=1 SOURCE_DATE_EPOCH=1 \
         BASE_REF="base@sha256:$hex" RPMS_REF="rpms@sha256:$hex" \
         KERNEL_RPMS_REF="kernel@sha256:$hex" SOURCE_REVISION="$hex" \
         TILO_HARDWARE_PROFILE=lenovo-83ed TILO_RELEASE_ARCHITECTURE=aarch64 \
         TILO_FIRMWARE_CANDIDATE="$firmware" TILO_FIRMWARE_MANIFEST_SHA256="$hex" \
         TILO_WINDOWS_PROVIDER_INPUT_CLASS=development-only \
         FEX_PAYLOAD_REF="$fex" WINDOWS_GUEST_REF= \
         "$provenance" "$tmp/bad-windows-provider.json" >/dev/null 2>&1); then
  ok 'one-off Lenovo Windows provider provenance binds both digests and development status'
else
  bad 'development Windows provider provenance omitted a digest or accepted an incomplete pair'
fi

exit "$fail"
