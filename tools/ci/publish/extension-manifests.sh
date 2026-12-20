#!/usr/bin/env bash
# Downloadable system-extension manifests (tools/extensions, os/usr/share/tilo/system-extensions/
# README.md, "Downloaded system extensions") for the published OS images: t's
# extension-manifests-{x86_64,aarch64} checks resolve them, publish-extension-manifests-{x86_64,
# aarch64} sign and publish them.
#
#   extension-manifests.sh resolve ARCH OUT   resolve every extension inside each published
#                                             OS image's ARCH child, natively: the image's own
#                                             rpm database is the base, its own dnf5 and rpmkeys
#                                             fetch and check upstream packages; holds no
#                                             credentials (as root in a micro-VM step)
#   extension-manifests.sh publish OUT DIR...     sign each resolved manifest under DIR with the
#                                             extension-manifest key and publish it
#                                             (tools/extensions/publish.sh)
#
# The images: T_INPUT_IMAGES, space-separated (registry.tilo.so/tilo/{tilo,tilo-ci,tilo-vm} by
# :tag or @sha256:), else tilo:latest, tilo-vm:latest and tilo-vm:<arch>-ci, skipping those not
# published. T_INPUT_EXPECTED_CONTENT_SHA256, a reviewed media-codecs content hash
# (resolve.py content-sha256), binds one immutable image: only media-codecs is resolved, and
# its content must match. T_INPUT_PUBLISH=false qualifies that image without promoting the
# manifest into the client feed (--sign-only, which requires the hash); true, the default,
# promotes it, still checked against the hash when one is given.
set -euo pipefail
. "$(dirname -- "${BASH_SOURCE[0]}")/lib.sh"
cd "$repo_root"
package_base=https://code.tilo.so/api/packages/tilo/generic
expected=${T_INPUT_EXPECTED_CONTENT_SHA256:-}
promote=${T_INPUT_PUBLISH:-true}
[[ $promote == true || $promote == false ]] || die "publish must be true or false, not $promote"

case ${1:-} in
  resolve)
    arch=${2:?usage: extension-manifests.sh resolve ARCH OUT}
    out=${3:?}
    [[ $(uname -m) == "$arch" ]] || die "extensions resolve natively, not $arch on $(uname -m)"
    case $arch in x86_64) platform=amd64 ;; aarch64) platform=arm64 ;; *) die "no job for $arch" ;; esac
    dnf install -y --setopt=install_weak_deps=False podman skopeo fuse-overlayfs jq python3 >/dev/null
    read -r -a images <<< "${T_INPUT_IMAGES:-}"
    explicit=true
    if ((${#images[@]} == 0)); then
      explicit=false
      images=(registry.tilo.so/tilo/tilo:latest registry.tilo.so/tilo/tilo-vm:latest "registry.tilo.so/tilo/tilo-vm:$arch-ci")
    fi
    if [[ $promote == false || -n $expected ]]; then
      [[ ${#images[@]} == 1 && ${images[0]} == *@sha256:* && $expected =~ ^[0-9a-f]{64}$ ]] \
        || die 'qualification requires one immutable image and a reviewed content hash'
    fi
    mkdir -p "$out"
    scratch=$(mktemp -d)
    trap 'rm -rf "$scratch"' EXIT
    jobs=0
    for image in "${images[@]}"; do
      [[ $image =~ ^(registry\.tilo\.so/tilo/tilo(-ci|-vm)?)(:[A-Za-z0-9_][A-Za-z0-9_.-]{0,127}|@sha256:[0-9a-f]{64})$ ]] \
        || die "not a published OS image: $image"
      repository=${BASH_REMATCH[1]}
      # Only an absent default tag is optional. Keep registry failures visible even
      # if another channel resolves, so we don't silently drop a published base.
      raw=$scratch/manifest.json
      if ! skopeo inspect --retry-times 3 --raw "docker://$image" >"$raw" 2>"$scratch/inspect-error"; then
        if [[ $explicit == false ]] && grep -Eqi 'manifest unknown|name unknown' "$scratch/inspect-error"; then
          echo "$image is not published; skipping it"
          continue
        fi
        cat "$scratch/inspect-error" >&2
        die "could not inspect $image"
      fi
      # This architecture's child: of an index, or the image itself.
      if jq -e .manifests "$raw" >/dev/null; then
        digest=$(jq -r --arg p "$platform" '[.manifests[] | select(.platform.os == "linux" and .platform.architecture == $p)][0].digest // empty' "$raw")
      else
        digest=sha256:$(sha256sum "$raw" | cut -d' ' -f1)
        [[ $(skopeo inspect --retry-times 3 "docker://$repository@$digest" | jq -r .Architecture) == "$platform" ]] || digest=
      fi
      [[ -n $digest ]] || { echo "$image has no $arch child"; continue; }
      child=$repository@$digest
      key=$arch-${digest:7:16}
      [[ ! -d $out/$key ]] || continue
      mkdir -p "$out/$key"
      echo "$arch: $child ($image)"
      podman pull -q "$child" >/dev/null
      for recipe in tools/extensions/*/recipe.toml; do
        id=$(basename "$(dirname "$recipe")")
        [[ -z $expected || $id == media-codecs ]] || continue
        qualification=()
        [[ -z $expected ]] || qualification=(--expected-content-sha256 "$expected")
        # One extension that does not resolve (an upstream repository out of step with the
        # base) keeps its last published manifest and does not hold back the others: it is
        # named in <id>.failed, which publish reports as its own failure once the rest are out.
        if ! podman run --rm --network host --security-opt label=disable \
          --volume "$PWD/tools/extensions:/extensions:ro" --volume "$out/$key:/out" \
          --entrypoint python3 "$child" /extensions/resolve.py resolve \
          --recipe "/extensions/$id/recipe.toml" --image "$child" --out "/out/$id.json" \
          || ! python3 tools/extensions/resolve.py check "$out/$key/$id.json" "${qualification[@]}"; then
          [[ -z $expected ]] || die "$id did not resolve for $child"
          rm -f "$out/$key/$id.json"
          echo "$id did not resolve for $child ($image)" | tee "$out/$key/$id.failed" >&2
        fi
      done
      # Prebuilt sysext images (the Windows compatibility payload) are pinned, not resolved:
      # the OS build publishes one with a descriptor per commit.
      if [[ -z $expected ]]; then
        revision=$(podman image inspect "$child" --format '{{ index .Config.Labels "org.opencontainers.image.revision" }}')
        if [[ $revision =~ ^[0-9a-f]{40}$ ]]; then
          descriptor=$scratch/descriptor-$key.json
          status=$(curl --silent --show-error --retry 3 --output "$descriptor" --write-out '%{http_code}' \
            "$package_base/tilo-windows-compat-image/$arch-$revision/descriptor.json")
          case $status in
            404) echo "no Windows compatibility system extension was published for $revision" ;;
            200)
              fingerprint=$(podman run --rm --security-opt label=disable \
                --volume "$PWD/tools/extensions:/extensions:ro" \
                --entrypoint python3 "$child" /extensions/resolve.py fingerprint)
              sha256=$(jq -er .sha256 "$descriptor")
              python3 tools/extensions/sysext_image.py manifest --id windows-compat --descriptor "$descriptor" \
                --url "$package_base/tilo-windows-compat-image/$arch-$sha256/tilo-windows-compat.raw" \
                --fingerprint "$fingerprint" --image "$child" --arch "$arch" --out "$out/$key/windows-compat.json"
              python3 tools/extensions/resolve.py check "$out/$key/windows-compat.json" ;;
            *) die "reading the Windows compatibility descriptor answered HTTP $status" ;;
          esac
        fi
      fi
      podman rmi -f "$child" >/dev/null 2>&1 || true
      jobs=$((jobs + 1))
    done
    ((jobs > 0)) || die "no published image matched $arch among ${images[*]}"
    echo "resolved $jobs $arch image(s)"
    ;;
  publish)
    out=${2:?missing output directory}
    shift 2
    (($#)) || die 'usage: extension-manifests.sh publish OUT DIR...'
    use_cosign
    dnf install -y --setopt=install_weak_deps=False jq >/dev/null 2>&1 || command -v jq >/dev/null
    export TILO_PACKAGE_PUBLIC_BASE_URL=$package_base TILO_PACKAGE_TOKEN=${TILO_PACKAGES_TOKEN:-}
    export TILO_EXPECTED_EXTENSION_CONTENT_SHA256=$expected
    . os/dev/configure-cosign-kms.sh
    public_key=$scratch/extension-public-key.pem
    cosign public-key --key "$COSIGN_KEY_REF" > "$public_key" \
      || die 'could not read the extension-manifest public key from KMS'
    cmp --silent keys/extensions.pub "$public_key" || die 'the KMS extension-manifest key does not match keys/extensions.pub'
    mapfile -t manifests < <(find "$@" -type f -name '*.json' -print 2>/dev/null | LC_ALL=C sort)
    ((${#manifests[@]})) || die 'no job resolved a manifest'
    mkdir -p "$out"
    if [[ $promote == false ]]; then
      [[ -n $expected ]] || die 'a sign-only run qualifies one image against a reviewed content hash'
      # The resolver's outputs are inputs to this job. Sign a copy under the
      # declared output root so the consumer can retrieve the exact signed bytes.
      [[ ${#manifests[@]} == 1 && ${manifests[0]##*/} == media-codecs.json ]] \
        || die 'qualification requires exactly one media-codecs manifest'
      cp -- "${manifests[0]}" "$out/media-codecs.json"
      bash tools/extensions/publish.sh --sign-only "$out/media-codecs.json"
      [[ -s $out/media-codecs.json.sig ]] || die 'missing qualification signature'
      exit 0
    fi
    failed=0
    for manifest in "${manifests[@]}"; do
      bash tools/extensions/publish.sh "$manifest" || failed=1
    done
    mapfile -t unresolved < <(find "$@" -type f -name '*.failed' -print 2>/dev/null | LC_ALL=C sort)
    for note in "${unresolved[@]}"; do
      echo "not published: $(cat "$note")" >&2
      failed=1
    done
    ((failed == 0)) || exit 1
    sha256sum "${manifests[@]}" > "$out/resolved.sha256"
    ;;
  *) die 'usage: extension-manifests.sh resolve ARCH OUT | publish OUT DIR...' ;;
esac
