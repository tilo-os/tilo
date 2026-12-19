#!/usr/bin/env bash
# Emit the reproducible OS release's SLSA v1 provenance predicate. The caller
# signs it as an in-toto attestation bound to RELEASE_DIGEST. SOURCE_REVISION is
# the commit, or `{commit}` for the signing step to fill in (tools/ci/publish/
# oci-attest.sh); the invocation is the commit's time, which orders releases.
set -euo pipefail

out="${1:-provenance.json}"
: "${RELEASE_DIGEST:?RELEASE_DIGEST is required}"
: "${TILO_GENERATION:?TILO_GENERATION is required}"
: "${SOURCE_DATE_EPOCH:?SOURCE_DATE_EPOCH is required}"
: "${BASE_REF:?BASE_REF is required}"
: "${SOURCE_REVISION:?SOURCE_REVISION is required}"
invocation="$(git -C "$(dirname "$0")" log -1 --format=%ct HEAD)"
[[ "$invocation" =~ ^[0-9]+$ ]] || { printf 'release provenance: no commit time\n' >&2; exit 1; }

require_digest_ref() {
  local digest
  case "$2" in
    *@sha256:*) ;;
    *) printf 'release provenance: %s is not digest-pinned: %s\n' "$1" "$2" >&2; exit 1 ;;
  esac
  digest="${2##*@sha256:}"
  [ "${#digest}" -eq 64 ] && case "$digest" in *[!0-9a-f]*) false ;; *) true ;; esac || {
    printf 'release provenance: %s has an invalid sha256 digest\n' "$1" >&2
    exit 1
  }
}
require_digest_ref BASE_REF "$BASE_REF"
# Keep the architecture, image, kernel and snapshot together until writing
# the predicate. A single native image has only its own two package inputs.
inputs="${TILO_RELEASE_CHILDREN_JSON:-}"
if [[ -n $inputs ]]; then
  jq -e '
    def pin($prefix): startswith($prefix) and (ltrimstr($prefix) | test("^sha256:[0-9a-f]{64}$"));
    type == "array" and (map(.architecture) | sort) == ["aarch64", "x86_64"]
    and (map(.digest) | unique | length) == 2
    and (map(.kernel) | unique | length) == 2
    and (map(.rpms) | unique | length) == 2
    and all(.[];
      (.digest | test("^sha256:[0-9a-f]{64}$"))
      and (.kernel | pin("registry.tilo.so/tilo/tilo-kernel@"))
      and (.rpms | pin("registry.tilo.so/tilo/rpms@")))
  ' <<<"$inputs" >/dev/null || {
    printf 'release provenance: the index needs both native child, kernel and RPM digests\n' >&2
    exit 1
  }
else
  require_digest_ref RPMS_REF "${RPMS_REF:?RPMS_REF is required}"
  require_digest_ref KERNEL_RPMS_REF "${KERNEL_RPMS_REF:?KERNEL_RPMS_REF is required}"
  inputs=$(jq -cn --arg kernel "$KERNEL_RPMS_REF" --arg rpms "$RPMS_REF" '[{kernel:$kernel,rpms:$rpms}]')
fi
release_hash="${RELEASE_DIGEST#sha256:}"
[ "$release_hash" != "$RELEASE_DIGEST" ] && [ "${#release_hash}" -eq 64 ] \
  && case "$release_hash" in *[!0-9a-f]*) false ;; *) true ;; esac \
  || { printf 'release provenance: invalid RELEASE_DIGEST\n' >&2; exit 1; }
app_collection="${TILO_APP_COLLECTION_SHA256:-}"
if [ -n "$app_collection" ]; then
  [ "${#app_collection}" -eq 64 ] \
    && case "$app_collection" in *[!0-9a-f]*) false ;; *) true ;; esac \
    || { printf 'release provenance: invalid TILO_APP_COLLECTION_SHA256\n' >&2; exit 1; }
fi
desktop_payload="${TILO_DESKTOP_PAYLOAD_SHA256:-}"
if [ -n "$desktop_payload" ]; then
  [ "${#desktop_payload}" -eq 64 ] \
    && case "$desktop_payload" in *[!0-9a-f]*) false ;; *) true ;; esac \
    || { printf 'release provenance: invalid TILO_DESKTOP_PAYLOAD_SHA256\n' >&2; exit 1; }
fi
sbom_hash="${TILO_SBOM_SHA256:-}"
if [ -n "$sbom_hash" ]; then
  [[ "$sbom_hash" =~ ^[0-9a-f]{64}$ ]] \
    || { printf 'release provenance: invalid TILO_SBOM_SHA256\n' >&2; exit 1; }
fi
hardware_profile="${TILO_HARDWARE_PROFILE:-generic}"
release_architecture="${TILO_RELEASE_ARCHITECTURE:-}"
firmware_candidate="${TILO_FIRMWARE_CANDIDATE:-}"
firmware_manifest="${TILO_FIRMWARE_MANIFEST_SHA256:-}"
windows_input_class="${TILO_WINDOWS_PROVIDER_INPUT_CLASS:-repository-pinned}"
fex_payload_ref="${FEX_PAYLOAD_REF:-}"
windows_guest_ref="${WINDOWS_GUEST_REF:-}"
case "$hardware_profile" in
  generic)
    [ -z "$firmware_candidate$firmware_manifest" ] \
      || { printf 'generic provenance cannot carry board firmware\n' >&2; exit 1; } ;;
  lenovo-83ed)
    [ "$release_architecture" = aarch64 ] \
      || { printf 'Lenovo provenance requires native aarch64 build\n' >&2; exit 1; }
    require_digest_ref TILO_FIRMWARE_CANDIDATE "$firmware_candidate"
    [[ "$firmware_candidate" =~ ^code\.tilo\.so/tilo/[a-z0-9][a-z0-9._-]*@sha256:[0-9a-f]{64}$ \
       && "$firmware_manifest" =~ ^[0-9a-f]{64}$ ]] \
      || { printf 'Lenovo provenance requires pinned board firmware\n' >&2; exit 1; } ;;
  lenovo-21n1-lcd|lenovo-21n1-oled|dell-xps13-9345)
    [[ $release_architecture == aarch64 && -z $firmware_candidate$firmware_manifest \
       && $RPMS_REF =~ ^registry\.tilo\.so/tilo/rpms@sha256:[0-9a-f]{64}$ ]] \
      || { printf '%s requires native aarch64 and firmware from the frozen RPM snapshot\n' "$hardware_profile" >&2; exit 1; } ;;
  orangepi-3b-v2-1)
    [ "$release_architecture" = aarch64 ] && [ -z "$firmware_candidate$firmware_manifest" ] \
      || { printf 'Orange Pi provenance requires native aarch64 and repository firmware\n' >&2; exit 1; } ;;
  *) printf 'unsupported hardware profile in provenance\n' >&2; exit 1 ;;
esac
case "$windows_input_class" in
  repository-pinned) ;;
  development-only)
    [ "$hardware_profile" = lenovo-83ed ] && [ "$release_architecture" = aarch64 ] \
      || { printf 'development Windows provider requires Lenovo aarch64 provenance\n' >&2; exit 1; }
    require_digest_ref FEX_PAYLOAD_REF "$fex_payload_ref"
    require_digest_ref WINDOWS_GUEST_REF "$windows_guest_ref"
    [[ "$fex_payload_ref" =~ ^(registry|code)\.tilo\.so/tilo/[a-z0-9][a-z0-9._/-]*@sha256:[0-9a-f]{64}$ \
       && "$windows_guest_ref" =~ ^(registry|code)\.tilo\.so/tilo/[a-z0-9][a-z0-9._/-]*@sha256:[0-9a-f]{64}$ ]] \
      || { printf 'development Windows provider needs paired registry digests\n' >&2; exit 1; } ;;
  *) printf 'unsupported Windows provider input class in provenance\n' >&2; exit 1 ;;
esac
hardware_definition=""
if [ "$hardware_profile" != generic ]; then
  hardware_definition="$(sha256sum "$(dirname "$0")/../hardware/profiles/$hardware_profile.json" | cut -d' ' -f1)"
fi

jq -n \
  --arg source "git+ssh://code.tilo.so/tilo/tilo@$SOURCE_REVISION" \
  --arg invocation "$invocation" \
  --arg digest "$RELEASE_DIGEST" \
  --arg base "$BASE_REF" \
  --argjson inputs "$inputs" \
  --arg app_collection "$app_collection" \
  --arg desktop_payload "$desktop_payload" \
  --arg sbom_hash "$sbom_hash" \
  --arg hardware_profile "$hardware_profile" \
  --arg hardware_definition "$hardware_definition" \
  --arg release_architecture "$release_architecture" \
  --arg firmware_candidate "$firmware_candidate" \
  --arg firmware_manifest "$firmware_manifest" \
  --arg windows_input_class "$windows_input_class" \
  --arg fex_payload_ref "$fex_payload_ref" \
  --arg windows_guest_ref "$windows_guest_ref" \
  --arg generation "$TILO_GENERATION" \
  --arg epoch "$SOURCE_DATE_EPOCH" \
  '{
    buildDefinition: {
      buildType: "https://tilo.sh/buildtypes/bootc-os/v1",
      externalParameters: ({generation: ($generation|tonumber)}
        + if $hardware_profile == "generic" then {}
          else {architecture: $release_architecture, hardwareProfile: $hardware_profile,
                firmwareManifestSha256: $firmware_manifest}
          end
        + if $hardware_definition == "" then {}
          else {hardwareDefinitionSha256: $hardware_definition} end
        + if ($inputs | length) == 1 then {}
          else {
            children: ($inputs | map({architecture, digest})),
            kernelInputs: ($inputs | map({architecture, ref: .kernel})),
            rpmInputs: ($inputs | map({architecture, ref: .rpms}))
          } end
        + if $windows_input_class == "development-only" then
            {windowsProvider: {inputClass: "development-only",
              runtimeAcceptanceVerified: false, fexRef: $fex_payload_ref,
              guestRef: $windows_guest_ref}}
          else {} end),
      internalParameters: {
        sourceDateEpoch: ($epoch|tonumber),
        expectedReleaseDigest: $digest
      },
      resolvedDependencies: (
        ([{uri: $source}, {uri: $base}]
        + ($inputs | map({uri: .rpms}, {uri: .kernel})))
        + if $app_collection == "" then []
          else [{uri: ("tilo-app-collection:sha256:" + $app_collection)}]
          end
        + if $desktop_payload == "" then []
          else [{uri: ("tilo-desktop-payload:sha256:" + $desktop_payload)}]
          end
        + if $firmware_candidate == "" then []
          else [{uri: $firmware_candidate}]
          end
        + if $windows_input_class == "development-only" then
            [{uri: $fex_payload_ref}, {uri: $windows_guest_ref}]
          else [] end
      )
    },
    runDetails: {
      builder: {id: "https://code.tilo.so/tilo/t/os-release-v1"},
      metadata: {invocationId: $invocation},
      byproducts: ([{
        name: "independent-rebuild",
        uri: "urn:tilo:verification:manifest-digest-equal"
      }] + if $sbom_hash == "" then [] else [{
        name: "spdx-sbom",
        uri: ("sha256:" + $sbom_hash)
      }] end)
    }
  }' > "$out"
