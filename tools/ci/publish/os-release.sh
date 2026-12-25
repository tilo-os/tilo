#!/usr/bin/env bash
# The OS release: the release image
# os-release-image-ARCH composed (os/image/build-layer.sh, TILO_OS_FLAVOUR=release), sealed and
# checked, its boot artifacts signed with the EFI and PCR keys in KMS, signed with the release key,
# attested and published as registry.tilo.so/tilo/tilo:gen<N>, <version> and latest. A board of
# release_boards in os/image/layers.toml has a release of its own, os-release-image-BOARD
# (TILO_OS_BOARD): the same steps, with the board for ARCH, published to
# the repository the board's update origin names, as <board>-<commit>, <board>-gen<N> in the
# board's own series (os/dev/board-generation.sh) and <board>-latest.
#
#   os-release.sh seal TARGET IMAGE OUT      check IMAGE/oci and install it as a device does.
#                                            The install seals the UKI with its composefs digest.
#                                            OUT holds the sealed OCI layout and signing request.
#                                            For a generic image it also holds disk.qcow2 for
#                                            os-boot-proof.sh, required before signing.
#   os-release.sh sign-boot SEALED OUT       the EFI and PCR signatures of SEALED/boot, into
#                                            OUT/boot, with the keys in KMS (tools/signing/
#                                            boot-signer.sh); runs nothing of the image
#   os-release.sh apply TARGET SEALED SIGNED OUT
#                                            no secrets: the signatures verified against the
#                                            pinned keys and added under /boot, the image installed
#                                            once more to prove the seal still holds
#   os-release.sh inventory TARGET APPLIED OUT  archive with SPDX SBOM and SLSA provenance
#   os-release.sh preview-apply TARGET SEALED OUT  install again with disposable boot signatures
#   os-release.sh index DIR                  the index of DIR/x86_64 and DIR/aarch64 into DIR/index,
#                                            with its provenance
#   os-release.sh sign DIR                   with the release key in KMS: each image and the
#                                            index signed, their provenance and a freshness
#                                            statement attested (os/dev/release-freshness.sh)
#   os-release.sh publish DIR                the images as gen<N>-ARCH, the index as gen<N>, on a
#                                            final version tag <version>, and latest, each gen
#                                            tag once
#   os-release.sh sign-board BOARD DIR       the board's image in DIR signed, attested and stated
#                                            fresh as `sign` does an architecture's
#   os-release.sh publish-board BOARD DIR    the board's image as <board>-<commit> and
#                                            <board>-gen<N>, each once, then <board>-latest; an
#                                            empty series gets its seed as gen1 first
#   os-release.sh reproduce TARGET COMPILED OUT
#                                            no secrets: the release image built again, every
#                                            action in this one step from the tree COMPILED (an
#                                            independent compile), and compared with the one
#                                            os-release-image-ARCH composed; a difference fails,
#                                            with a report of it in OUT
#   os-release.sh rehearse TARGET APPLIED OUT inventory, sign and publish with throwaway
#                                            keys into the OCI layout OUT/registry, as a release tag
#                                            of this tree would, with no credentials
#
# TARGET is an architecture, x86_64 or aarch64, or a board of release_boards.
set -euo pipefail
. "$(dirname -- "${BASH_SOURCE[0]}")/lib.sh"
cd "$repo_root"
repository=registry.tilo.so/tilo/tilo
board=

# TARGET (above) as $arch, and for a board $board and its repository.
target() {
  case $1 in
    x86_64 | aarch64) arch=$1 ;;
    *)
      board=$1
      arch=$(python3 -I os/dev/hardware_profile.py --release-architecture "$board")
      repository=$(python3 -I os/dev/hardware_profile.py --release-repository "$board")
      export TILO_OS_REPOSITORY=$repository ;;
  esac
}

# The release image's directory under /target/os/ARCH.
image_dir() {
  printf 'release-image%s' "${board:+-$board}"
}

oci_arch() {
  case $1 in
    x86_64) echo amd64 ;;
    aarch64) echo arm64 ;;
    *) die "unknown architecture $1" ;;
  esac
}

# The installer runs in a root guest. The separate boot job owns KVM.
guest_tools() {
  local p missing=()
  for p in dosfstools btrfs-progs systemd-container binutils socat qemu-img jq; do
    rpm -q "$p" >/dev/null 2>&1 || missing+=("$p")
  done
  command -v podman >/dev/null || missing+=(podman skopeo fuse-overlayfs e2fsprogs util-linux python3)
  if ((${#missing[@]})); then
    if [[ ${1:-} == offline ]]; then
      die "the VM image lacks ${missing[*]} (tools/ci/packages/os-vm.txt and qemu-$arch.txt)"
    fi
    dnf install -y --setopt=install_weak_deps=False "${missing[@]}" >/dev/null
  fi
  modprobe fuse 2>/dev/null || true
  modprobe loop 2>/dev/null || true
  use_cosign
}

# Both paths install and verify the disk. Only the generic boot test needs
# a QCOW2. Board kernels need the physical machine's device tree, so discard
# their scratch disk before exporting the sealed image.
install_for_boot() {
  local out=$1 disks=$scratch/boot-output/qcow2
  TILO_DISK_RAW=${board:+1} install_disk localhost/tilo:release 2>&1 | tee "$out/install.log"
  if [[ -z $board ]]; then
    mv "$disks/disk.qcow2" "$out/disk.qcow2"
  else
    rm "$disks/disk.raw"
  fi
}

cmd_seal() {
  local image=$1 out=$2
  [[ -f $image/oci/index.json ]] || die "$image holds no OS image layout (oci/)"
  if [[ -n $board ]]; then guest_tools; else guest_tools offline; fi
  local id load_started=$SECONDS
  echo "Loading the $arch release image into container storage"
  id=$(podman pull "oci:$image/oci")
  echo "TILO_SEAL_TIMING phase=load seconds=$((SECONDS - load_started))"
  [[ $(podman image inspect --format '{{.Digest}}' "$id") == "$(cat "$image/digest")" ]] || die "$image/oci is not the image $image/digest names"
  podman tag "$id" localhost/tilo:release
  [[ $(podman image inspect --format '{{index .Labels "org.tilo.rust-lto"}}' localhost/tilo:release) == thin ]] \
    || die 'a release ships thin-LTO binaries: the image is not os-release-image'
  rm -rf "$out"
  mkdir -p "$out" "$scratch/boot-output" "$scratch/boot-run"

  # The finished tree, inside the image and without a network.
  podman run --rm --network=none --security-opt label=disable \
    -v "$repo_root/tools/ci/image_smoke.py:/run/image-smoke.py:ro" localhost/tilo:release \
    python3 -I -B /run/image-smoke.py 2>&1 | tee "$out/image-smoke.log"

  if [[ -n $board ]]; then check_board "$out"; fi
  install_for_boot "$out"
  echo 'ok    the image installs onto a disk, which sealed its UKI'
  # Transfer the installed image to apply without recompressing the root filesystem.
  local started=$SECONDS
  python3 -IB tools/ci/os/sealed_layout.py localhost/tilo:release "$image/oci" "$scratch/export" "$out/oci" > "$out/digest"
  echo "TILO_SEAL_TIMING phase=export seconds=$((SECONDS - started))"
  bash os/dev/sign-target-prediction.sh prepare-install localhost/tilo:release "$out/boot"
}

# A board's image, as a board gets it: its profile and update origin, the Lenovo's sound stack, and
# installed onto a disk, which seals its UKI. It is not booted: its UKI carries the board's device
# tree, which systemd-stub hands the kernel in place of the one QEMU's virt machine describes
# itself with, so the kernel would look for the board's controllers, console and storage and
# find none of QEMU's. It boots only on the board.
check_board() {
  local out=$1 origin
  origin=$repository:$board-$(git rev-parse --verify HEAD) || die 'the seal names its commit: git = true'
  podman run --rm --network=none --entrypoint /bin/cat localhost/tilo:release /usr/lib/tilo/hardware-profile.json \
    | jq -e --arg board "$board" --arg arch "$arch" --arg origin "$origin" \
      '.id == $board and .architecture == $arch and .target_update_ref == $origin' >/dev/null \
    || { echo "FAIL  the image is not $board's release of this commit, following $origin"; return 1; }
  echo "ok    the image is $board's, following $origin"
  if [[ $board == lenovo-83ed ]]; then
    podman run --rm --network=none --entrypoint bash \
      -v "$repo_root/os/tests/board_audio_contract.sh:/run/board_audio_contract.sh:ro" \
      localhost/tilo:release /run/board_audio_contract.sh --root / 2>&1 | tee "$out/audio.log" \
      || { echo 'FAIL  the sound stack is incomplete'; return 1; }
  fi
}

cmd_sign_boot() {
  local sealed=$1 out=$2
  [[ -s $sealed/boot/message.bin ]] || die "$sealed/boot holds no boot signing request"
  use_signing_tools awscli2
  rm -rf "$out"
  mkdir -p "$out"
  cp -a "$sealed/boot" "$out/boot"
  boot_signing_role
  bash os/dev/sign-target-prediction.sh sign "$out/boot" "$repo_root/tools/signing/boot-signer.sh"
}

# Use the signed snapshot the native layers consumed, and the installed
# image's clock. Looking up the current registry tag can describe a later build.
provenance() {
  local dir=$1 epoch=$2 rpms
  shift 2
  . os/base-snapshot.env
  rpms=$(cat "/target/publish/rpm-snapshot/$arch/rpms-ref") || die 'a release needs a verified RPM snapshot'
  [[ $rpms =~ ^registry\.tilo\.so/tilo/rpms@sha256:[0-9a-f]{64}$ ]] || die "invalid snapshot $rpms"
  env RELEASE_DIGEST="$(cat "$dir/digest")" TILO_GENERATION="$(cat "$dir/generation")" \
    SOURCE_DATE_EPOCH="$epoch" BASE_REF="$BASE_REF" RPMS_REF="$rpms" SOURCE_REVISION='{commit}' "$@" \
    bash os/dev/release-provenance.sh "$dir/provenance.json"
}

cmd_apply() {
  local sealed=$1 signed=$2 out=$3 id
  guest_tools
  id=$(load_for_disk "$sealed/oci")
  [[ $(podman image inspect --format '{{.Digest}}' "$id") == "$(cat "$sealed/digest")" ]] \
    || die 'the loaded image does not match the sealed manifest'
  podman tag "$id" localhost/tilo:release
  # The seal checks an image of a package set no release tag has published; a release ships none.
  [[ $(podman image inspect --format '{{index .Labels "org.tilo.rpms.trust"}}' localhost/tilo:release) != unsigned ]] \
    || die 'a release installs from a published RPM snapshot, not the unsigned set of its run'
  rm -rf "$out"
  mkdir -p "$out" "$scratch/boot-output" "$scratch/boot-run"
  cp -a "$signed/boot" "$scratch/boot"
  # Only /boot changes: the composefs digest the UKI seals, which the install checks, holds. The
  # layer is dated as the image is, so the same signatures make the same image.
  SOURCE_DATE_EPOCH=$(podman image inspect --format '{{.Created.Unix}}' localhost/tilo:release) \
    TILO_EFI_SIGNING_CERT_SHA256=$(publication TILO_EFI_SIGNING_CERT_SHA256) \
    bash os/dev/sign-target-prediction.sh apply localhost/tilo:release "$scratch/boot"
  id=$(podman image inspect --format '{{.Id}}' localhost/tilo:release)
  install_for_boot "$out"
  [[ $(podman image inspect --format '{{.Id}}' localhost/tilo:release) == "$id" ]] \
    || die 'adding the signed /boot sidecars moved the composefs digest the UKI seals'
  save_archive localhost/tilo:release "$out"

  podman image inspect --format '{{.Created.Unix}}' localhost/tilo:release > "$out/epoch"
}

# The scan must see the final archive including the signed boot artifacts.
# Run it in a separate sandbox so its heap can grow without restarting any
# VM, and a retry reads the exact bytes that passed the second install.
cmd_inventory() {
  local applied=$1 out=$2 digest epoch syft=$scratch/syft
  digest=$(cat "$applied/digest")
  epoch=$(cat "$applied/epoch")
  [[ $epoch =~ ^[0-9]+$ && $digest =~ ^sha256:[0-9a-f]{64}$ ]] || die "invalid applied image metadata"
  [[ $(archive_digest "$applied/image.oci.tar") == "$digest" ]] || die "applied image digest changed"
  # The scanner reads the archive without executing its programs. The
  # installed image, not the scanner host, determines the platform.
  [[ $(python3 -I tools/ci/publish/oci-index.py --platform "$applied/image.oci.tar") == "linux/$(oci_arch "$arch")" ]] \
    || die "applied image does not target $arch"
  mkdir -p "$out"
  cp "$applied"/{generation,digest,install.log} "$out/"
  if [[ -n ${TILO_PUBLISH_DRY_RUN:-} ]]; then
    ln -sT "$(realpath -e "$applied/image.oci.tar")" "$out/image.oci.tar"
  else
    cp --reflink=auto "$applied/image.oci.tar" "$out/image.oci.tar"
  fi
  RUNNER_TEMP=$syft GITHUB_PATH=$syft/path TILO_ASSET_OFFLINE=1 bash os/dev/install-cached-syft.sh >/dev/null
  echo "Scanning the installed $arch image $digest for the SPDX inventory"
  # A full board scan can exceed 50 GiB and force a retry. Give Go a
  # soft target for Syft alone, leaving room for the inventory graph.
  GOMEMLIMIT=${GOMEMLIMIT:-36GiB} SYFT_CHECK_FOR_APP_UPDATE=false SYFT_PARALLELISM=2 \
    "$syft/tilo-syft-tools/syft" -q \
    "oci-archive:$out/image.oci.tar" --output "spdx-json=$scratch/sbom.json"
  # Normalize Syft's per-run clock and namespace to the image.
  jq -e --arg digest "$digest" --arg created "$(date -u -d "@$epoch" +%Y-%m-%dT%H:%M:%SZ)" '
    select(.spdxVersion == "SPDX-2.3" and (.packages | type == "array"))
    | .documentNamespace = ("https://tilo.sh/spdx/os/" + ($digest | sub(":"; "-")))
    | .creationInfo.created = $created' "$scratch/sbom.json" > "$out/sbom.spdx.json"
  board_provenance
  provenance "$out" "$epoch" TILO_SBOM_SHA256="$(sha256sum < "$out/sbom.spdx.json" | cut -d' ' -f1)" \
    TILO_RELEASE_ARCHITECTURE="$arch" KERNEL_RPMS_REF="$(kernel_ref "$arch")" "${board_args[@]}"
  printf 'release image %s: %s, generation %s\n' "${board:-$arch}" "$digest" "$(cat "$out/generation")"
}

# What a board's provenance binds besides (os/dev/release-provenance.sh), as board_args: the
# board, and the firmware its image carries, by digest.
board_provenance() {
  board_args=()
  case $board in
    '') ;;
    lenovo-83ed)
      board_args=(TILO_HARDWARE_PROFILE=lenovo-83ed
        "TILO_FIRMWARE_CANDIDATE=$(publication TILO_LENOVO_FIRMWARE_REF)"
        "TILO_FIRMWARE_MANIFEST_SHA256=$(publication TILO_LENOVO_FIRMWARE_MANIFEST_SHA256)") ;;
    lenovo-21n1-lcd|lenovo-21n1-oled|dell-xps13-9345)
      board_args=("TILO_HARDWARE_PROFILE=$board") ;;
    *) die "no release provenance for the board $board" ;;
  esac
}

kernel_ref() {
  . os/kernel-snapshot.env
  case $1 in
    x86_64) printf '%s' "$KERNEL_RPMS_X86_64_REF" ;;
    aarch64) printf '%s' "$KERNEL_RPMS_AARCH64_REF" ;;
  esac
}

cmd_index() {
  local dir=$1 a digest index child kernel inputs epoch=0 child_epoch generation children=()
  . os/base-snapshot.env
  generation=$(cat "$dir/x86_64/generation")
  [[ $generation == "$(cat "$dir/aarch64/generation")" ]] || die "the two images carry different generations"
  python3 tools/ci/publish/oci-index.py "$dir/index" "$dir/x86_64/image.oci.tar" "$dir/aarch64/image.oci.tar"
  digest=$(cat "$dir/index/digest")
  index=$(tar -xOf "$dir/index/image.oci.tar" --occurrence=1 "blobs/sha256/${digest#sha256:}")
  for a in x86_64 aarch64; do
    # Bind each child to its actual platform in the index, then carry the
    # inputs from that child's predicate into the multi-architecture release.
    child=$(jq -er --arg arch "$(oci_arch "$a")" '.manifests[] | select(.platform.os == "linux" and .platform.architecture == $arch) | .digest' <<<"$index")
    kernel=$(kernel_ref "$a")
    inputs=$(jq -ce --arg arch "$a" --arg child "$child" --arg kernel "$kernel" --arg base "$BASE_REF" --arg generation "$generation" '
      .buildDefinition
      | select(.internalParameters.expectedReleaseDigest == $child
               and .externalParameters.generation == ($generation | tonumber))
      | [.resolvedDependencies[].uri] as $uris
      | select(($uris | index($kernel)) != null and ($uris | index($base)) != null)
      | [$uris[] | select(startswith("registry.tilo.so/tilo/rpms@"))] as $rpms
      | select($rpms | length == 1)
      | {architecture:$arch, digest:$child, kernel:$kernel, rpms:$rpms[0], epoch:.internalParameters.sourceDateEpoch}
    ' "$dir/$a/provenance.json") || die "$a provenance does not match its indexed image"
    child_epoch=$(jq -er .epoch <<<"$inputs")
    [[ $child_epoch =~ ^[1-9][0-9]*$ ]] || die "invalid $a build clock"
    if (( child_epoch > epoch )); then epoch=$child_epoch; fi
    children+=("$inputs")
  done
  printf '%s\n' "$generation" > "$dir/index/generation"
  RELEASE_DIGEST=$digest TILO_GENERATION=$generation SOURCE_DATE_EPOCH=$epoch BASE_REF=$BASE_REF SOURCE_REVISION='{commit}' \
    TILO_RELEASE_CHILDREN_JSON="[${children[0]},${children[1]}]" \
    bash os/dev/release-provenance.sh "$dir/index/provenance.json"
}

# Sign the image in DIR, attest its provenance and a freshness statement valid for a day.
sign_one() {
  local dir=$1
  bash tools/ci/publish/oci-sign.sh "$repository" "$dir"
  bash tools/ci/publish/oci-attest.sh "$repository" "$dir"
  RELEASE_DIGEST=$(cat "$dir/digest") TILO_GENERATION=$(cat "$dir/generation") SOURCE_REVISION=$T_COMMIT \
    FRESHNESS_TTL_SECONDS=86400 bash os/dev/release-freshness.sh "$dir/freshness.json"
  bash tools/ci/publish/oci-attest.sh "$repository" "$dir" freshness.json https://tilo.sh/security/release-freshness/v1
}

cmd_sign() {
  local dir=$1 d
  for d in "$dir/x86_64" "$dir/aarch64" "$dir/index"; do sign_one "$d"; done
}

cmd_sign_board() {
  sign_one "$1"
}

# A generation or commit can already exist after a partial release. Do
# not report a different image as the one this run signed.
publish_tags() {
  local dir=$1 held
  shift
  bash tools/ci/publish/oci-publish.sh release "$repository" "$dir" "$@"
  held=$(sed -n 's/.*"digest":"\(sha256:[0-9a-f]*\)".*/\1/p' "$dir/receipt.json")
  [[ $held == "$(cat "$dir/digest")" ]] \
    || die "$repository holds $held under this release's tags, not $(cat "$dir/digest")"
}

publish_board_tags() {
  publish_tags "$1" "fixed:$board-{commit}" "fixed:$board-gen{generation}" "$board-latest"
}

cmd_publish_board() {
  local dir=$1
  use_cosign
  REGISTRY_AUTH_FILE=$scratch/board-registry-auth.json
  export REGISTRY_AUTH_FILE
  registry_login "${repository%%/*}" "$REGISTRY_AUTH_FILE"
  bash os/dev/board-generation.sh "$board" --retain
  publish_board_tags "$dir"
}

cmd_publish() {
  local dir=$1 a
  # The images before the index naming them; latest last, once every durable name holds it.
  for a in x86_64 aarch64; do
    publish_tags "$dir/$a" "resume:gen{generation}-$a"
  done
  TILO_PUBLISH_INDEX_ONLY=1 publish_tags "$dir/index" 'fixed:gen{generation}' 'final:{version}' latest
}

cmd_reproduce() {
  local compiled=$1 out=$2 expected built root=$scratch/os
  expected=$(cat "/target/os/$arch/$(image_dir)/digest")
  rm -rf "$out" "$root"
  mkdir -p "$out" "$root/$arch"
  # Assemble only the independent builds here. The cold apps and browser
  # were packed alongside the originals by os-payload-release.
  compiled=$(realpath -e "$compiled")
  ln -s "$compiled" "$root/$arch/compiled-release"
  bash os/image/compile.sh --image "$compiled" "$root/$arch/compiled-release-image"
  cp -a "/target/os/$arch/recompiled-boot/tilo-greeter-boot" "$root/$arch/compiled-release-image/"
  TILO_OS_ROOT=$root TILO_OS_FLAVOUR=release TILO_OS_BOARD=$board \
    bash os/image/build-layer.sh rebuild "$arch" "$out/image"
  built=$(cat "$out/image/digest")
  if [[ $built =~ ^sha256:[0-9a-f]{64}$ && $built == "$expected" ]]; then
    printf '%s\n' "$built" > "$out/digest"
    printf 'ok    the independent rebuild of the %s release image is %s, byte for byte\n' "${board:-$arch}" "$built"
    rm -rf "$out/image"
    return
  fi
  printf 'FAIL  the independent rebuild is %s, os-release-image-%s %s\n' "$built" "${board:-$arch}" "$expected"
  python3 os/scripts/oci-image-diff.py "/target/os/$arch/$(image_dir)/oci" "$out/image/oci" > "$out/diff.txt" 2>&1 || true
  rm -rf "$out/image"
  # The matching layers alone can fill the log before the file differences.
  awk '!/^[[:space:]]*[0-9]+ same +/ && ++shown <= 200' "$out/diff.txt"
  exit 1
}

cmd_preview_apply() {
  local sealed=$1 out=$2
  export TILO_BOOT_SIGNER_DRY_RUN=$scratch/boot-keys TILO_BOOT_SIGNING_DRY_RUN=1
  cmd_sign_boot "$sealed" "$scratch/signed"
  cmd_apply "$sealed" "$scratch/signed" "$out"
}

cmd_rehearse() {
  local applied=$1 out=$2 dir
  dir=$out/release
  rm -rf "$out"
  mkdir -p "$out/registry"
  export TILO_PUBLISH_DRY_RUN=$out/registry
  export T_REF=tag:v0.0.0-rehearsal T_COMMIT
  T_COMMIT=$(git rev-parse --verify HEAD) || die 'the rehearsal names its commit: git = true'
  use_cosign
  cmd_inventory "$applied" "$dir"
  sign_one "$dir"
  if [[ -n $board ]]; then
    # The series as publishing reads it, and its seed verified where it is empty; moving the
    # registry's tags is the release's alone.
    [[ $(bash os/dev/board-generation.sh "$board") == "$(cat "$dir/generation")" ]] \
      || die "the image carries generation $(cat "$dir/generation"), not the next of the $board series"
    publish_board_tags "$dir"
  else
    publish_tags "$dir" "resume:gen{generation}-$arch"
  fi
  printf 'rehearsed the %s release into %s\n' "${board:-$arch}" "$out/registry"
}

command=${1:-}
case $command in
  seal | apply | inventory | preview-apply | reproduce | rehearse)
    target "${2:?usage: os-release.sh $command TARGET ...}"
    oci_arch "$arch" >/dev/null
    if [[ $command != inventory && $command != rehearse ]]; then
      [[ $(uname -m) == "$arch" ]] || die "the $arch release is built natively, not on $(uname -m)"
    fi
    shift 2 ;;
  sign-board | publish-board)
    target "${2:?usage: os-release.sh $command BOARD DIR}"
    [[ -n $board ]] || die "$2 is not a board"
    shift 2 ;;
  sign-boot | index | sign | publish) shift ;;
  *) die 'usage: os-release.sh seal|sign-boot|apply|inventory|preview-apply|index|sign|publish|sign-board|publish-board|reproduce|rehearse ...' ;;
esac
case $command in
  seal) cmd_seal "${1:?}" "${2:?}" ;;
  sign-boot) cmd_sign_boot "${1:?}" "${2:?}" ;;
  apply) cmd_apply "${1:?}" "${2:?}" "${3:?}" ;;
  inventory) cmd_inventory "${1:?}" "${2:?}" ;;
  preview-apply) cmd_preview_apply "${1:?}" "${2:?}" ;;
  index) cmd_index "${1:?}" ;;
  sign) require_commit; cmd_sign "${1:?}" ;;
  publish) cmd_publish "${1:?}" ;;
  sign-board) require_commit; cmd_sign_board "${1:?}" ;;
  publish-board) cmd_publish_board "${1:?}" ;;
  reproduce) cmd_reproduce "${1:?}" "${2:?}" ;;
  rehearse) cmd_rehearse "${1:?}" "${2:?}" ;;
esac
