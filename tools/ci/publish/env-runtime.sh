#!/usr/bin/env bash
# The env-runtime chain (os/Containerfile.env-runtime): the minimal userland every environment
# starts from, built natively per architecture from the frozen RPM snapshot, sealed into an
# `env-runtime` tapp per architecture and published as
# registry.tilo.so/tilo/env-runtime:set-<fingerprint>, which the OS image and the
# tilo-session-apps RPM resolve (os/dev/resolve-env-runtime.sh).
#
#   env-runtime.sh tree ARCH SNAPSHOT RPMS OUT
#                                           install the runtime into an empty root and export
#                                           OUT/env-runtime-tree-ARCH.tar from the snapshot
#                                           rpm-snapshot-ref.sh named in SNAPSHOT: the published
#                                           one, or this run's image-rpms-ARCH in RPMS while it
#                                           is not published, which no publisher seals (buildah
#                                           image, native)
#   env-runtime.sh packer OUT               build the packer into OUT/tilo-app-package (builder)
#   env-runtime.sh preview TREES PACKER OUT seal both trees with one throwaway key
#   env-runtime.sh seal TREES PACKER OUT SNAPSHOTS
#                                           check each tree against its signed snapshot and
#                                           seal both with TAPP_PUBLISHER_IDENTITY
#   env-runtime.sh dev-tree ARCH RPMS OUT   as tree, from the snapshot image-rpms-ARCH built in
#                                           this run (RPMS: its image.oci.tar and digest), for dev
#                                           images; no release seals it (buildah image, native)
#   env-runtime.sh dev ARCH TREES PACKER OUT
#                                           seal ARCH's dev tree with the dev key into OUT as
#                                           seal lays it out: the runtime a run's dev images ship
#                                           (os-dev-image-ARCH); nothing publishes it (builder)
#   env-runtime.sh image SEALED OUT         the published image of both tapps, one per platform,
#                                           joined into one index (buildah image)
#   env-runtime.sh resolve OUT             verify the release index for both OS payloads (ci-fast)
#   env-runtime.sh release OUT              publish OUT signed as set-<fingerprint>, unless that
#                                           tag already exists (skopeo image)
set -euo pipefail
. "$(dirname -- "${BASH_SOURCE[0]}")/lib.sh"
cd "$repo_root"
repository=registry.tilo.so/tilo/env-runtime

# Seal ARCH's runtime tree (TREE_TAR, its packages.txt inside) into OUT/env-runtime-ARCH.tapp,
# with its .id, .packages.txt and the snapshot it came from (RPMS_TXT) beside it. Both packages
# in a multi-platform image must use the same signing identity.
seal_tree() {
  local arch=$1 tree_tar=$2 rpms_txt=$3 packer=$4 out=$5 identity=$6 work tapp id version
  version=$(bash os/dev/resolve-env-runtime.sh --version)
  work=$scratch/env-runtime-$arch
  rm -rf "$work"
  mkdir -p "$work/tree"
  tar -xpf "$tree_tar" -C "$work/tree"
  mv "$work/tree/packages.txt" "$work/packages.txt"
  test -x "$work/tree/usr/bin/bash"
  tapp=$out/env-runtime-$arch.tapp
  id=$("$packer" seal-image --kind env-runtime --tree "$work/tree" \
    --id so.tilo.env-runtime --version "$version" \
    --name 'Tilo environment runtime' --arch "$arch" \
    --packages "$work/packages.txt" --identity "$identity" --output "$tapp")
  [[ $id =~ ^tapp:[0-9a-f]{64}$ ]] || die "the packer printed no package id for $arch"
  printf '%s\n' "$id" > "$out/env-runtime-$arch.id"
  cp "$work/packages.txt" "$out/env-runtime-$arch.packages.txt"
  cp "$rpms_txt" "$out/env-runtime-$arch.rpms.txt"
  printf '%s %s: %s files\n' "$arch" "$id" "$(find "$work/tree" -type f | wc -l)"
  rm -rf "$work"
}

# Install ARCH's runtime from the snapshot RPMS_REF (an image buildah's store holds or can
# pull) into an empty root, exported as OUT/env-runtime-tree-ARCH.tar, with SOURCE, what the
# snapshot is, in OUT/env-runtime-rpms-ARCH.txt.
build_tree() {
  local arch=$1 rpms_ref=$2 source=$3 out=$4 context
  [[ $(uname -m) == "$arch" ]] || die "the $arch runtime is built natively, not on $(uname -m)"
  . os/base-snapshot.env
  # The tree stage copies only its own definition; the repository's .containerignore (which
  # buildah applies, unlike BuildKit) leaves os/Containerfile.* out of a repository context.
  context=$scratch/env-runtime-context
  rm -rf "$context"
  install -D -m 0644 os/Containerfile.env-runtime "$context/os/Containerfile.env-runtime"
  mkdir -p "$out"
  b build --layers=false --timestamp 0 --file os/Containerfile.env-runtime --target tree \
    --build-arg "BASE_REF=$BASE_REF" --build-arg "RPMS_REF=$rpms_ref" \
    --output "type=tar,dest=$out/env-runtime-tree-$arch.tar" "$context"
  printf '%s\n' "$source" > "$out/env-runtime-rpms-$arch.txt"
  ls -l "$out"
}

# buildah with overlay storage, as oci-build.sh: vfs copies every layer of the RPM snapshot
# whole, which filled the micro-VM step's scratch disk before the build started.
use_buildah_overlay() {
  use_buildah
  export STORAGE_DRIVER=overlay
  printf '[storage]\ndriver = "overlay"\n' > "$CONTAINERS_STORAGE_CONF"
}

# OUT's publisher.hex, read from ARCH's sealed tapp, and SHA256SUMS of its tapps.
seal_index() {
  local out=$1 packer=$2 arch=$3 publisher tapp
  "$packer" inspect "$out/env-runtime-$arch.tapp" \
    | sed -n 's/^publisher-identity: ed25519:\([0-9a-f]\{64\}\)$/\1/p' > "$out/publisher.hex"
  publisher=$(cat "$out/publisher.hex")
  [[ $publisher =~ ^[0-9a-f]{64}$ ]] || die 'the sealed runtime names no publisher'
  # The offline installer reads one publisher.hex on either architecture.
  # Verifying against each package's own embedded key misses a split publisher.
  for tapp in "$out"/*.tapp; do
    "$packer" verify --trusted-key "$publisher" "$tapp"
  done
  (cd "$out" && sha256sum ./*.tapp > SHA256SUMS)
}

case ${1:-} in
  tree)
    arch=${2:?usage: env-runtime.sh tree ARCH SNAPSHOT RPMS OUT}
    snapshot=${3:?}
    rpms=${4:?}
    out=${5:?}
    use_buildah_overlay
    snapshot_for_build "$snapshot" "$rpms" "$arch"
    build_tree "$arch" "$rpms_ref" "$rpms_source" "$out"
    ;;
  dev-tree)
    arch=${2:?usage: env-runtime.sh dev-tree ARCH RPMS OUT}
    rpms=${3:?}
    out=${4:?}
    digest=$(cat "$rpms/digest")
    [[ $(archive_digest "$rpms/image.oci.tar") == "$digest" ]] || die "$rpms/image.oci.tar is not the build $digest"
    use_buildah_overlay
    rpms_ref=localhost/tilo-rpms:dev-$arch
    b tag "$(b pull -q "oci-archive:$rpms/image.oci.tar")" "$rpms_ref"
    build_tree "$arch" "$rpms_ref" "image-rpms-$arch $digest" "$out"
    ;;
  packer)
    out=${2:?usage: env-runtime.sh packer OUT}
    cargo build --release --locked -p tilo-app-package-cli --bin tilo-app-package
    mkdir -p "$out"
    cp "${CARGO_TARGET_DIR:-target}/release/tilo-app-package" "$out/"
    ;;
  preview|seal)
    trees=${2:?usage: env-runtime.sh preview|seal TREES PACKER OUT [SNAPSHOTS]}
    packer=${3:?}/tilo-app-package
    out=${4:?}
    identity=$(mktemp "$scratch/env-runtime-publisher.XXXXXXXX")
    trap 'rm -f "$identity"' EXIT
    if [[ $1 == seal ]]; then
      [[ -n ${TAPP_PUBLISHER_IDENTITY:-} ]] || die 'TAPP_PUBLISHER_IDENTITY is required to seal a release'
      require_runtime_snapshots "$trees" "${5:?missing verified snapshots}"
      printf '%s' "$TAPP_PUBLISHER_IDENTITY" > "$identity"
    else
      [[ ${T_REF:-} != tag:* ]] || die 'TAPP_PUBLISHER_IDENTITY is required to seal a release'
      python3 -c 'import json, secrets; print(json.dumps({"secret_key_hex": secrets.token_hex(32)}))' > "$identity"
      echo 'sealing both architectures with one throwaway key, publishing nothing'
    fi
    unset TAPP_PUBLISHER_IDENTITY
    rm -rf "$out"
    mkdir -p "$out"
    for arch in x86_64 aarch64; do
      seal_tree "$arch" "$trees/env-runtime-tree-$arch.tar" "$trees/env-runtime-rpms-$arch.txt" \
        "$packer" "$out" "$identity"
    done
    seal_index "$out" "$packer" x86_64
    ;;
  dev)
    arch=${2:?usage: env-runtime.sh dev ARCH TREES PACKER OUT}
    trees=${3:?}
    packer=${4:?}/tilo-app-package
    out=${5:?}
    unset TAPP_PUBLISHER_IDENTITY
    # The dev key (build-lib.sh's dev_owner_secret), so the same tree seals to the same bytes
    # and the dev images given it are served while it is as it was.
    echo "sealing this run's $arch runtime with the dev key for its dev images: nothing is published"
    rm -rf "$out"
    mkdir -p "$out"
    identity=$scratch/env-runtime-dev-publisher.json
    printf '{"secret_key_hex":"%s"}\n' "$dev_owner_secret" > "$identity"
    seal_tree "$arch" "$trees/env-runtime-tree-$arch.tar" "$trees/env-runtime-rpms-$arch.txt" \
      "$packer" "$out" "$identity"
    rm -f "$identity"
    seal_index "$out" "$packer" "$arch"
    ;;
  image)
    sealed=${2:?usage: env-runtime.sh image SEALED OUT}
    out=${3:?}
    . os/base-snapshot.env
    # The published stage only copies the tapps, so both platforms build on any node; every
    # FROM still needs its argument.
    for arch in x86_64 aarch64; do
      case $arch in
        x86_64) platform=linux/amd64 ;;
        aarch64) platform=linux/arm64 ;;
      esac
      rpms_ref=$(cat "$sealed/env-runtime-$arch.rpms.txt")
      bash tools/ci/publish/oci-build.sh "$sealed" os/Containerfile.env-runtime "$out/${platform#linux/}" \
        --target published --platform "$platform" --build-context "sealed=$sealed" \
        --build-arg "BASE_REF=$BASE_REF" --build-arg "RPMS_REF=$rpms_ref"
    done
    python3 tools/ci/publish/oci-index.py "$out" "$out/amd64/image.oci.tar" "$out/arm64/image.oci.tar"
    rm -rf "$out/amd64" "$out/arm64"
    ;;
  resolve)
    out=${2:?usage: env-runtime.sh resolve OUT}
    use_cosign
    mkdir -p "$out"
    rm -f "$out/runtime-ref"
    ref=$(bash os/dev/resolve-env-runtime.sh --release)
    printf '%s\n' "$ref" > "$out/runtime-ref"
    printf 'offline runtime %s\n' "$ref"
    ;;
  release)
    out=${2:?usage: env-runtime.sh release OUT}
    tag=$(bash os/dev/resolve-env-runtime.sh --tag)
    status=0
    bash os/dev/resolve-env-runtime.sh --exists || status=$?
    case $status in
      0) printf 'already published: %s:%s\n' "$repository" "$tag"; exit 0 ;;
      1) ;;
      *) die "could not ask the registry for $repository:$tag" ;;
    esac
    bash tools/ci/publish/oci-publish.sh release "$repository" "$out" "$tag" 'sha-{commit}'
    ;;
  *) die 'usage: env-runtime.sh tree|packer|preview|seal|image|resolve|release ...' ;;
esac
