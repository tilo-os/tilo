#!/usr/bin/env bash
# Images built on the OS image, each as root in a micro-VM step. The OS image itself is
# composed from layer actions (os/image/layers.toml, os/image/build-layer.sh) and comes here
# as the OCI layout os-image-<arch> left. Nothing here holds a secret or publishes:
# os-board-publish.sh pushes a board image from a trusted run on main.
#
#   os-image.sh dev ARCH IN OUT COMPILED
#                                  the dev image (os/Containerfile.dev: the dev-VM tools, sshd, the toolchain,
#                                  the dev-overrides components compiled in COMPILED by
#                                  os/image/compile.sh --dev) FROM the OS image in IN (IN/oci), as
#                                  an OCI layout in OUT/oci, its layers over the OS image's
#                                  composed with them, with OUT/digest and OUT/revision. With
#                                  TILO_DEV_LOOP=1 the development loop's, never published: it
#                                  keeps the OS image's local model catalog (the release's) in
#                                  place of model-catalog-dev-ARCH's and names no commit, so it
#                                  reads no Git (OUT/revision says development-loop)
#   os-image.sh board-base ARCH IN OUT COMPILED
#                                  shared development layers with the dev model catalog,
#                                  dated by the OS image. Only the final board names a commit.
#   os-image.sh dev-disk ARCH IN OUT COMPILED
#                                  install the development loop's image in the same VM,
#                                  keeping just the disk and install records in OUT
#   os-image.sh dev-packages ARCH BELOW OUT
#                                  the dev image's packages (os/Containerfile.dev's `dev-packages`:
#                                  the builder's toolchain, sshd, the dev apps) over the image's
#                                  layers below its binaries, the layout BELOW/oci (os-layer-trust's
#                                  full/), as the fragment OUT of the layers they add. Given to
#                                  `dev` as TILO_DEV_PACKAGES, they are laid over the OS image as
#                                  that stage, so a dev image of a changed program builds none of
#                                  them again
#   os-image.sh board BOARD IN OUT the board's sealed dev image (os/Containerfile.board: firmware,
#                                  device tree, initramfs, a UKI) FROM the aarch64 dev image `dev`
#                                  left in IN, as an OCI layout in OUT/oci, with OUT/digest, OUT/revision
#                                  and OUT/board; the Lenovo's audio stack checked inside it; and
#                                  its flashable disk in OUT/disk
#   os-image.sh board-disk BOARD IN OUT
#                                  the same disk, with the local manifest digest instead
#                                  of exporting a second, publishable copy of the OS
#
# They run in the OS assembler image (os/image/assembler.Containerfile), which has podman and
# the tools build-image.sh verifies its inputs with; a guest without them installs them first.
set -euo pipefail
. "$(dirname -- "${BASH_SOURCE[0]}")/lib.sh"
cd "$repo_root"
. os/dev/guest-disks.sh

# Root's tools in the guest: podman and what build-image.sh verifies its inputs with.
guest_tools() {
  command -v podman >/dev/null && command -v skopeo >/dev/null && command -v jq >/dev/null \
    || dnf install -y --setopt=install_weak_deps=False podman skopeo fuse-overlayfs e2fsprogs \
      util-linux jq python3 >/dev/null
  modprobe fuse 2>/dev/null || true
  modprobe loop 2>/dev/null || true
  if [[ ! -c /dev/fuse ]]; then
    mount -t devtmpfs devtmpfs /dev
    mkdir -p /dev/pts /dev/shm
    [[ $(stat -f -c %T /dev/pts) == devpts ]] || mount -t devpts -o gid=5,mode=620,ptmxmode=666 devpts /dev/pts
    mountpoint -q /dev/shm || mount -t tmpfs -o mode=1777 tmpfs /dev/shm
  fi
  use_cosign
  guest_writeback
  guest_memory_watch
  in_guest=1
  # /var/lib/containers is the step's own scratch disk: native overlay, no loop volume needed.
  podman info --format '{{.Store.GraphDriverName}} {{.Store.GraphRoot}}'
}

# An image in DIR into podman's store as NAME: the OS image's layout (DIR/oci, composed from
# layers, named by its digest whatever commit's run composed it), or an archive `dev` left,
# checked to be of this commit.
load_image() {
  local dir=$1 name=$2 revision=$3 id
  if [[ -d $dir/oci ]]; then
    id=$(podman pull -q "oci:$dir/oci")
    [[ $(podman image inspect --format '{{.Digest}}' "$id") == "$(cat "$dir/digest")" ]] || die "$dir/oci is not the image $dir/digest names"
  else
    [[ $(cat "$dir/revision") == "$revision" ]] \
      || die "$dir/image.oci.tar is of $(cat "$dir/revision"), this build of $revision"
    [[ $(archive_digest "$dir/image.oci.tar") == "$(cat "$dir/digest")" ]] || die "$dir/image.oci.tar is not the build"
    id=$(podman pull -q "oci-archive:$dir/image.oci.tar")
  fi
  podman tag "$id" "$name"
}

# Keep the parent's compressed blobs byte for byte. Only export and compress
# the new layers, even when many boards build on the same development image.
export_fragment() {
  local image=$1 parent=$2 fragment=$3 action=$4
  local built=$scratch/$action-built inputs=$scratch/$action-inputs.json
  python3 -I tools/ci/os/oci_layers.py export "$image" "$parent" "$built"
  printf '{"inputs":{},"inputsDigest":""}' > "$inputs"
  rm -rf "$fragment"
  python3 -I tools/ci/os/oci_layers.py take "$parent" "$built" "$fragment" "$action" "$inputs"
  rm -rf "$built"
}

# os/Containerfile.board on the dev image BASE, sealed, as podman's localhost/tilo-board:ci. The
# UKI seals the digest bootc computes from the first build's committed layers.
# The second build replaces only the UKI. Disk installation verifies the seal.
build_board() {
  local board=$1 base=$2 image=$3 revision=$4 tool_base id cfs context
  tool_base=$(. os/base-snapshot.env && printf '%s' "${BASE_REF:-}")
  [[ $tool_base =~ ^registry\.tilo\.so/tilo/fedora-bootc@sha256:[0-9a-f]{64}$ ]] \
    || die 'os/base-snapshot.env must pin the Fedora tooling base by digest'
  # The files its Containerfile copies, not the checkout (os/dev/build-context.py).
  context=$(python3 -I os/dev/build-context.py os/Containerfile.board \
    --epoch "${SOURCE_DATE_EPOCH:-0}") \
    || die "could not stage the build context of os/Containerfile.board"
  local firmware=os/hardware/firmware/$board
  if [[ $board == raspberry-pi-500 ]]; then
    # Derive the tree once from this image's kernel for both sealing passes.
    command -v fdtget >/dev/null || dnf install -y --setopt=install_weak_deps=False dtc
    firmware=$scratch/pi-500
    mkdir -p "$firmware"
    podman run --rm --network none --entrypoint /bin/sh "$base" -ec '
      set -- /usr/lib/modules/*/dtb/broadcom/bcm2712-d-rpi-5-b.dtb
      test "$#" = 1
      cat "$1"
    ' > "$scratch/pi-5-d0.dtb"
    bash os/dev/pi-500-tree.sh "$scratch/pi-5-d0.dtb" "$firmware/bcm2712-rpi-500.dtb"
  fi
  local common=(--jobs 2 --security-opt label=disable -f os/Containerfile.board
    --build-context "board-firmware=$firmware"
    --build-arg "BASE_IMAGE=$base" --build-arg "BASE_REF=$tool_base" --build-arg "RPMS_REF=$RPMS_REF"
    --build-arg "TILO_HARDWARE_PROFILE=$board" --build-arg "TILO_TARGET_IMGREF=$image"
    --label "org.opencontainers.image.revision=$revision"
    --label "org.opencontainers.image.version=${image##*:}")
  podman build "${common[@]}" --build-arg "TILO_CFS_DIGEST=$(printf '0%.0s' $(seq 128))" \
    -t localhost/tilo-board:unsealed "$context"
  phase board-cfs-digest
  id=$(podman image inspect --format '{{.Id}}' localhost/tilo-board:unsealed)
  cfs=$(bash os/dev/local-composefs-digest.sh "$id")
  printf '%s: composefs digest %s\n' "$board" "$cfs"
  phase board-sealed
  podman build "${common[@]}" --build-arg "TILO_CFS_DIGEST=$cfs" -t localhost/tilo-board:ci "$context"
  # Only the UKI may differ: the digest was computed from the first build's rootfs layers.
  local unsealed sealed
  unsealed=$(podman image inspect --format '{{json .RootFS.Layers}}' "$id")
  sealed=$(podman image inspect --format '{{json .RootFS.Layers}}' localhost/tilo-board:ci)
  [[ ${sealed%,*} == "${unsealed%,*}" ]] || die "$board: the sealed build rebuilt rootfs layers the digest was computed from"
  board_layers=$sealed
  board_cfs_digest=$cfs
}

# The frozen RPM snapshot the build installs from, as RPMS_REF: the one rpm-snapshot-ARCH named
# (it verified the published set's signature and provenance), loaded from image-rpms-ARCH's copy
# under its name so the build pulls nothing, as the OS image's layers take it
# (os/image/build-layer.sh). Only a release tag publishes snapshots, so on main and branches a
# changed package set has none until a release tag publishes it; the build then installs from the
# set image-rpms-ARCH built in this run, which build-image.sh takes unsigned
# (TILO_RPMS_TRUST=unsigned) and labels so (org.tilo.rpms.trust), and which nothing signs or
# publishes. Nothing here asks the registry, so the step is served while its inputs are the same.
rpms_snapshot() {
  local arch=$1 built=/target/publish/rpms/$1 id
  snapshot_for_build "/target/publish/rpm-snapshot/$arch" "$built" "$arch" podman
  RPMS_REF=$rpms_ref
  if [[ $rpms_source == "$rpms_ref" ]]; then
    [[ $(archive_digest "$built/image.oci.tar") == "${RPMS_REF##*@}" ]] \
      || die "image-rpms-$arch is not the published snapshot $RPMS_REF"
    id=$(podman pull -q "oci-archive:$built/image.oci.tar")
    podman tag "$id" registry.tilo.so/tilo/rpms:given
    [[ $(podman image inspect --format '{{.Digest}}' "$RPMS_REF") == "${RPMS_REF##*@}" ]] \
      || die "the copy of $RPMS_REF did not load under its digest"
  else
    export TILO_RPMS_TRUST=unsigned
  fi
}

# The flashable disk of the sealed board image NAME, into DIR/disk.qcow2, never
# booted: installed as build-image.sh installs a dev disk, following tilo-vm:BOARD-ci, which
# os-board-publish.sh moves. A Rockchip disk carries the loader its mask ROM reads in front
# of the ESP (build-image.sh builds it with os/dev/build-orangepi-uboot.sh).
# The Pi firmware starts U-Boot from the ESP. SD images grow on first boot.
install_board_disk() {
  local board=$1 name=$2 dir=$3 id size=64G loader= pi= rockchip= config
  config=$(python3 -I os/dev/sd-boot.py --rockchip-config "$board")
  id=$(podman image inspect --format '{{.Id}}' "$name")
  if [[ $board == raspberry-pi-* ]]; then
    size=16G pi=$board
    export TILO_ASSET_OFFLINE=1
    command -v rpm2archive >/dev/null || dnf install -y --setopt=install_weak_deps=False /usr/bin/rpm2archive
  elif [[ -n $config ]]; then
    rockchip=$board
    size=16G
    if [[ -n ${TILO_ROCKCHIP_LOADER:-} ]]; then
      # Same pin and FIT checks as a local build, without a compiler in this VM.
      loader=$TILO_ROCKCHIP_LOADER
      [[ -s $loader/pins.sha256 ]] || die "$board: missing Rockchip loader in $loader"
      command -v fdtget >/dev/null || dnf install -y --setopt=install_weak_deps=False dtc
    else
      loader=$scratch/rockchip-loader
      bash tools/ci/publish/rockchip-tools.sh
    fi
  fi
  rpm -q dosfstools btrfs-progs systemd-container binutils qemu-img >/dev/null 2>&1 \
    || dnf install -y --setopt=install_weak_deps=False dosfstools btrfs-progs systemd-container binutils qemu-img >/dev/null
  rm -rf "$dir"
  mkdir -p "$dir"
  TILO_EXPECT_SEALED_DIGEST=${board_cfs_digest:?} \
    TILO_IMAGE=$name TILO_SKIP_BUILD=1 TILO_DISTROBOX= TILO_OUTPUT=$scratch/board-disk \
    TILO_RUN=$scratch/board-disk-run TILO_TARGET_IMGREF=registry.tilo.so/tilo/tilo-vm:$board-ci \
    TILO_DISK_SIZE=$size TILO_DISK_RASPBERRY_PI=$pi TILO_DISK_ROCKCHIP=$rockchip TILO_ROCKCHIP_LOADER=$loader TILO_QCOW2_COMPRESS=1 \
    TMPDIR=/var/tmp bash os/dev/build-image.sh
  # The image was sealed with the digest install computes: an install that resealed it would
  # leave a disk of another image than the one published.
  [[ $(podman image inspect --format '{{.Id}}' "$name") == "$id" ]] \
    || die "$board: install computed another composefs digest than the build sealed"
  mv "$scratch/board-disk/qcow2/disk.qcow2" "$dir/disk.qcow2"
  if [[ -n $loader ]]; then
    # Keep the exact loader pair for independent readback after conversion.
    mkdir "$dir/rockchip"
    cp "$loader"/{idbloader.img,u-boot.itb,pins.sha256,LICENSE.rkbin} "$dir/rockchip/"
    cp "$loader"/src/{u-boot-*.tar.gz,arm-trusted-firmware-*.tar.gz} "$dir/rockchip/"
  fi
}

# How long each part took, for finding what a build spends its time on.
phase_started=$SECONDS phase_name=start in_guest=0
# Each line stamped with the seconds since its phase began: a build is one podman build of many
# steps, and its own output names no times.
stamped() {
  local line
  while IFS= read -r line; do printf '[+%ss] %s\n' "$((SECONDS - phase_started))" "$line"; done
}
phase() {
  printf 'TILO_IMAGE_TIMING phase=%s seconds=%s\n' "$phase_name" "$((SECONDS - phase_started))"
  [[ $in_guest == 0 ]] || guest_disk_report "$phase_name"
  phase_name=$1 phase_started=$SECONDS
}
trap 'phase end' EXIT

case ${1:-} in
  dev|dev-disk|board-base)
    arch=${2:?usage: os-image.sh dev ARCH IN OUT}
    in=${3:?}
    out=${4:?}
    [[ $(uname -m) == "$arch" ]] || die "the $arch dev image builds natively, not on $(uname -m)"
    guest_tools
    compiled=${5:?usage: os-image.sh dev ARCH IN OUT COMPILED}
    if [[ $1 == dev-disk ]]; then
      [[ ${TILO_DEV_LOOP:-0} == 1 ]] || die 'dev-disk is only for the development loop'
      disk_out=$out
      out=$scratch/dev-layout
    fi
    if [[ $1 == board-base ]]; then
      revision=board-base
    elif [[ ${TILO_DEV_LOOP:-0} == 1 ]]; then
      revision=development-loop
    else
      revision=$(git rev-parse --verify HEAD) || die 'the build names its commit: git = true'
    fi
    phase load
    load_image "$in" localhost/tilo:ci "$revision"
    # A supplied dev-packages stage already installed from the verified snapshot.
    # Its FROM still needs the reference, but no remaining step mounts the RPM repo.
    if [[ -n ${TILO_DEV_PACKAGES:-} ]]; then
      RPMS_REF=$(cat "$TILO_DEV_PACKAGES/rpms-ref")
      [[ -n $RPMS_REF ]] || die "missing RPM reference for $TILO_DEV_PACKAGES"
    else
      rpms_snapshot "$arch"
    fi
    export RPMS_REF
    # tilo-vm moves a machine only onto a dev image whose base is no older than the one it
    # runs; the OS image's own clock is its base's and RPM snapshot's, so the commit's time
    # orders dev bases, as it did in Build / OS dev. The dev components come compiled
    # (os-compile-dev-<arch>): nothing compiles here. While no release tag has published this
    # tree's env-runtime the OS image ships none; the dev image then ships env-runtime-dev-<arch>'s,
    # built from this run's image-rpms-<arch> and sealed with a throwaway key, trusted by it alone.
    # Its local model catalog is model-catalog-dev-<arch>'s, which names the runtimes of this tree.
    # Its commit is its org.opencontainers.image.revision label, which adds no layer: publishing
    # checks it, and the dev channel moves only forward along main by it. Its layers are dated
    # by the OS image's clock (its base's and RPM snapshot's), not by the commit or the time they
    # were built, so a dev layer whose content is the same is the same blob in the next build,
    # and a publication sends it once.
    epoch=$(podman image inspect --format '{{index .Labels "org.tilo.source-date-epoch"}}' localhost/tilo:ci)
    [[ $epoch =~ ^[1-9][0-9]*$ ]] || die "the OS image carries no clock but '$epoch'"
    # The development loop's image (TILO_DEV_LOOP=1, os-dev-image-lean-<arch>) is never published:
    # it builds no runtime and keeps the OS image's catalog, the release's; it names no commit, and
    # its base is dated by the OS image's clock, so nothing here reads Git and a commit that
    # changes none of its inputs gives the same image.
    catalog=/target/model-catalog/dev/$arch base_created= label=
    # Sealed board images never enter the dev VM update channel. Keep the
    # dev catalog, but let build-dev-image.sh use the OS base's own time.
    if [[ $revision == development-loop ]]; then
      catalog=
    elif [[ $revision != board-base ]]; then
      base_created=$(date -u -d "@$(git log -1 --format=%ct)" +%Y-%m-%dT%H:%M:%SZ)
      label="--label org.opencontainers.image.revision=$revision"
    fi
    # The dev packages (os-dev-packages-ARCH), laid over the OS image as the dev image's
    # `dev-packages` stage: their layers are the same for every OS image of one package set.
    below=$in/oci
    if [[ -n ${TILO_DEV_PACKAGES:-} ]]; then
      phase dev-packages
      python3 -I tools/ci/os/oci_layers.py view "$scratch/dev-base" "$in/oci" "$TILO_DEV_PACKAGES" >/dev/null
      label+=" --build-context dev-packages=container-image://$(podman pull -q "oci:$scratch/dev-base/oci")"
      below=$scratch/dev-base/oci
    fi
    phase build
    SOURCE_DATE_EPOCH=$epoch TILO_DEV_BASE=localhost/tilo:ci TILO_DEV_IMAGE=localhost/tilo-vm:ci \
      TILO_DEV_BASE_CREATED=$base_created \
      TILO_COMPILED_DEV=$compiled \
      TILO_DEV_ENV_RUNTIME=/target/publish/env-runtime/dev/$arch \
      TILO_DEV_MODEL_CATALOG=$catalog \
      TILO_DISTROBOX= TILO_OUTPUT=$scratch/dev-output TMPDIR=/var/tmp \
      TILO_BUILD_ARGS=$label \
      bash os/dev/build-dev-image.sh 2>&1 | stamped
    # Kept as the layers it added over the OS image's, composed with them: the OS image's
    # layers are the same blobs in both, stored and sent once.
    phase push
    rm -rf "$out"
    export_fragment localhost/tilo-vm:ci "$below" "$scratch/dev-fragment" dev-image
    # An install here can reference the original blobs. Compose the same
    # manifest either way so the installer still checks the image digest.
    layout=(compose --copy)
    if [[ $1 == dev-disk ]]; then layout=(view); fi
    python3 -I tools/ci/os/oci_layers.py "${layout[@]}" "$out" "$in/oci" ${TILO_DEV_PACKAGES:+"$TILO_DEV_PACKAGES"} \
      "$scratch/dev-fragment"
    printf '%s\n' "$revision" > "$out/revision"
    if [[ $1 == dev-disk ]]; then
      phase install
      bash tools/ci/publish/os-dev-disk.sh "$arch" "$out" "$disk_out"
    fi
    ;;
  dev-packages|board-packages)
    # Hardware keeps the native build tools. Only VM acceptance runs need
    # the additional desktop clients in the following Containerfile stage.
    packages_stage=dev-packages
    if [[ $1 == board-packages ]]; then packages_stage=dev-builder-packages; fi
    arch=${2:?usage: os-image.sh dev-packages ARCH BELOW OUT}
    below=${3:?}
    out=${4:?}
    [[ $(uname -m) == "$arch" ]] || die "the $arch dev packages build natively, not on $(uname -m)"
    guest_tools
    phase load
    podman tag "$(podman pull -q "oci:$below/oci")" localhost/tilo-below:ci
    # Dated as the image's layers are, by the clock of the bottom one: the dev image they are laid
    # under is built with the same.
    epoch=$(podman image inspect --format '{{index .Labels "org.tilo.source-date-epoch"}}' localhost/tilo-below:ci)
    [[ $epoch =~ ^[1-9][0-9]*$ ]] || die "the layers below carry no clock but '$epoch'"
    rpms_snapshot "$arch"
    phase build
    # The flags os/dev/build-dev-image.sh builds the rest of the dev image with (os/dev/_common.sh),
    # over the files os/Containerfile.dev copies (os/dev/build-context.py).
    dev_context=$(python3 -I os/dev/build-context.py os/Containerfile.dev --epoch "$epoch") \
      || die 'could not stage the build context of os/Containerfile.dev'
    podman build --jobs 4 --security-opt label=disable -f os/Containerfile.dev --target "$packages_stage" \
      --build-arg DEV_PACKAGES_BASE=localhost/tilo-below:ci --build-arg "RPMS_REF=$RPMS_REF" \
      --build-arg "SOURCE_DATE_EPOCH=$epoch" --source-date-epoch "$epoch" --rewrite-timestamp \
      --tag localhost/tilo-dev-packages:ci "$dev_context" 2>&1 | stamped
    phase push
    export_fragment localhost/tilo-dev-packages:ci "$below/oci" "$out" dev-packages
    printf '%s\n' "$RPMS_REF" > "$out/rpms-ref"
    ;;
  board|board-disk)
    board=${2:?usage: os-image.sh board BOARD IN OUT}
    in=${3:?}
    out=${4:?}
    arch=$(python3 -I os/dev/hardware_profile.py --architecture "$board")
    [[ $(uname -m) == "$arch" ]] || die "the $board image builds natively on $arch, not on $(uname -m)"
    guest_tools
    revision=$(git rev-parse --verify HEAD) || die 'the build names its commit: git = true'
    phase load
    load_image "$in" localhost/tilo-vm:ci "$revision"
    phase firmware
    bash "$repo_root/tools/ci/publish/board-firmware.sh" "$board"
    # The snapshot the OS image was built from, as the dev image takes it.
    rpms_snapshot "$arch"
    # The board image's update origin: the tag os-board-publish.sh pushes it under.
    phase build
    build_board "$board" localhost/tilo-vm:ci "registry.tilo.so/tilo/tilo-vm:main-${revision:0:7}-$board" "$revision"
    if [[ $1 == board-disk ]]; then
      # This disk installs directly from local storage. Hash that manifest
      # before installation without recompressing every layer for publication.
      phase manifest
      mkdir -p "$out"
      digest=$(skopeo inspect --format '{{.Digest}}' containers-storage:localhost/tilo-board:ci)
      [[ $digest =~ ^sha256:[0-9a-f]{64}$ ]] || die "$board: missing local image digest"
      printf '%s\n' "$digest" > "$out/digest"
      printf '%s\n' "$revision" > "$out/revision"
    else
      phase save
      export_fragment localhost/tilo-board:ci "$in/oci" "$scratch/board-fragment" board
      python3 -I tools/ci/os/oci_layers.py compose --copy "$out" "$in/oci" "$scratch/board-fragment"
      # The disk installs from local storage. Its seal must cover precisely
      # the layers of the image that goes to the development channel.
      published=$(skopeo inspect --config "oci:$out/oci:tilo" | jq -ce --arg revision "$revision" '
        select(.config.Labels["org.opencontainers.image.revision"] == $revision) | .rootfs.diff_ids
      ') || die "$board: exported image does not name commit $revision"
      [[ $published == "$board_layers" ]] || die "$board: exported layers differ from the sealed image"
      printf '%s\n' "$revision" > "$out/revision"
    fi
    printf '%s\n' "$board" > "$out/board"
    if [[ $board == lenovo-83ed ]]; then
      # Its sound card needs the topology, DSP firmware and UCM profile in the image; booting
      # it on the laptop is the only test of the sound itself.
      phase audio
      podman run --rm --network none --entrypoint bash \
        -v "$repo_root/os/tests/board_audio_contract.sh:/run/board_audio_contract.sh:ro" \
        localhost/tilo-board:ci /run/board_audio_contract.sh --root /
    fi
    phase disk
    install_board_disk "$board" localhost/tilo-board:ci "$out/disk"
    ;;
  *) die 'usage: os-image.sh dev|dev-disk|board-base ARCH IN OUT COMPILED | dev-packages ARCH BELOW OUT | board|board-disk BOARD IN OUT' ;;
esac
