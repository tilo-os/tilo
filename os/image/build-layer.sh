#!/usr/bin/env bash
# One action of the OS image (os/image/layers.toml), as t runs it.
#
#   build-layer.sh rebuild ARCH OUT              repeat the release actions in a fresh TILO_OS_ROOT
#   build-layer.sh rebuild-platform ARCH PLATFORM  independent layers shared by related boards
#   build-layer.sh base ARCH OUT                 the pinned base as the registry serves it,
#                                                into OUT/oci (no root)
#   build-layer.sh release-payload ARCH          pack both native compiles with one set of ephemeral keys
#   build-layer.sh image NAME ARCH OUT           an image action's targets (the OS builder,
#                                                the side builds), each into OUT/<target>/oci
#   build-layer.sh layer NAME ARCH OUT           a layer action: its piece's target built
#                                                over the image of every layer below, kept
#                                                as the fragment of the layers it added
#   build-layer.sh compose ARCH OUT              the image of every layer, into OUT/oci, with
#                                                OUT/digest (no root)
#
# Image and layer actions run as root in a micro-VM step, in the OS assembler image
# (os/image/assembler.Containerfile: podman, skopeo, cosign and the tools build-image.sh
# verifies its inputs with, baked in rather than installed by every build). Each builds
# through os/dev/build-image.sh, which resolves and verifies the kernel and the other pins
# as a whole build does, with the base, the RPM snapshot and the layers below given as
# images (TILO_LAYER_ARGS) instead of fetched or built again: a layer action reruns when
# its piece or what it reads changes, or a layer below it does, and never otherwise. An
# action asks a registry only for what its piece reads that no need gives it (the kernel,
# the environment runtime, the generation): t never serves a job that connects out.
#
# What the actions it builds on left is under /target/os/ARCH (TILO_OS_ROOT/ARCH, for a build of
# them all in one step), as their checks' outputs:
#   base/oci                     the base
#   builder/<target>/oci         the OS builder;  tools/<target>/oci  the side builds
#   payload/<target>/oci         the apps' packing, a release's in release-payload/
#   compiled/                    the compiled tree (os/image/compile.sh); a release's in
#                                compiled-release/; what of it the apps are packed from in
#                                compiled-apps/ (compiled-release-apps/), and what of it the
#                                image layer installs, all but the desktop's programs, in
#                                compiled-image/ (compiled-release-image/)
#   chromium/                    the browser's engine, for a compiled tree without it
#   boot/                        the initramfs's greeter, for a compiled tree without it
#   layers/<layer>/              the fragment of the layers that layer action added; a
#                                release's own layers in release-layers/<layer>/, a board
#                                release's in board-layers/<board>/<layer>/
#
# The image is a development image: no LTO, the development owner key, its UKI sealing a
# placeholder composefs digest. With TILO_OS_FLAVOUR=release it is the image a release seals and
# signs (tools/ci/publish/os-release.sh): thin LTO from compiled-release/, the registry owner's
# key (os/publication.env); the layers marked `release` in os/image/layers.toml, which those
# change, are built again into release-layers/, the others are the development image's. With
# TILO_OS_BOARD=<board> as well it is that board's release image: the layers marked `board`,
# which read the hardware profile, are built again with it into board-layers/<board>/, with the
# board's firmware (os/publication.env), its update origin (the tag of this commit's board release,
# <release repository>:<board>-<commit>) and the generation of its series
# (os/dev/board-generation.sh).
set -euo pipefail
. "$(dirname -- "${BASH_SOURCE[0]}")/../../tools/ci/publish/build-lib.sh"
cd "$repo_root"
. os/dev/guest-disks.sh
# The kernel an action installs from: the pinned one, unless the run names another.
. os/image/kernel-env.sh

# How long each part of an action took, for finding what a build spends its time on.
phase_started=$SECONDS phase_name=start
phase() {
  printf 'TILO_LAYER_TIMING phase=%s seconds=%s\n' "$phase_name" "$((SECONDS - phase_started))"
  [[ $in_guest == 0 ]] || guest_disk_report "$phase_name"
  phase_name=$1 phase_started=$SECONDS
  guest_memory
}
# In the micro-VM step (guest_devices sets it): the guest's memory after each part, and on a
# failure what its kernel said. t measures a VM step by the guest memory it touched, which the
# page cache fills; this tells the build's own use (AnonPages, Shmem) from the cache's, and an
# allocation failure in the guest (virtio-fs, fuse) from one the host returned.
in_guest=0
guest_memory() {
  [[ $in_guest == 1 ]] || return 0
  printf 'TILO_LAYER_MEMORY %s\n' "$(grep -E '^(MemTotal|MemFree|MemAvailable|Cached|Dirty|Shmem|Slab|SUnreclaim|AnonPages):' /proc/meminfo | tr -s ' ' | tr '\n' ';')"
}
on_exit() {
  local status=$?
  phase end
  if [[ $in_guest == 1 && $status != 0 ]]; then
    printf 'TILO_LAYER_GUEST kernel=%s min_free_kbytes=%s\n' "$(uname -r)" "$(cat /proc/sys/vm/min_free_kbytes)"
    df -h -t tmpfs -t ext4 -t overlay -t virtiofs 2>&1 | sed 's/^/TILO_LAYER_GUEST df: /'
    dmesg 2>&1 | grep -i -E 'virtio|fuse|alloc|oom|memory' | tail -60 | sed 's/^/TILO_LAYER_GUEST dmesg: /'
  fi
}
trap on_exit EXIT

layers_in_order() {
  python3 -I -c 'import tomllib,sys; print(" ".join(l["name"] for l in tomllib.load(open(sys.argv[1],"rb"))["layer"]))' \
    os/image/layers.toml
}

layer_field() {
  python3 -I -c '
import tomllib, sys
plan = tomllib.load(open(sys.argv[1], "rb"))
for kind in ("layer", "image"):
    for l in plan.get(kind, []):
        if l["name"] == sys.argv[2]:
            v = l.get(sys.argv[3], "")
            print(" ".join(v) if isinstance(v, list) else str(v).lower() if isinstance(v, bool) else v)
' os/image/layers.toml "$1" "$2"
}

board_layer() {
  [[ -n $board && $(layer_field "$1" board) == true ]]
}

# Where image action NAME left its targets: a release's own where it differs in one (`release`).
image_dir() {
  if [[ $flavour == release && $(layer_field "$1" release) == true ]]; then
    echo "$os/release-$1"
  else
    echo "$os/$1"
  fi
}

fragment_dir() {
  if [[ -n $platform && $(layer_field "$1" platform) == true ]]; then
    echo "$os/platform-layers/$platform/$1"
  elif board_layer "$1"; then
    echo "$os/board-layers/$board/$1"
  elif [[ $flavour == release && $(layer_field "$1" release) == true ]]; then
    echo "$os/release-layers/$1"
  else
    echo "$os/layers/$1"
  fi
}

# The guest's devices for podman: fuse for its storage, loop for the disk steps.
guest_devices() {
  in_guest=1
  guest_writeback
  guest_memory_watch
  modprobe fuse 2>/dev/null || true
  modprobe loop 2>/dev/null || true
  if [[ ! -c /dev/fuse ]]; then
    mount -t devtmpfs devtmpfs /dev
    mkdir -p /dev/pts /dev/shm
    [[ $(stat -f -c %T /dev/pts) == devpts ]] || mount -t devpts -o gid=5,mode=620,ptmxmode=666 devpts /dev/pts
    mountpoint -q /dev/shm || mount -t tmpfs -o mode=1777 tmpfs /dev/shm
  fi
  use_cosign
}

# The frozen RPM snapshot, as the run resolved it: rpm-snapshot-ARCH's (tools/ci/publish/
# rpm-snapshot-ref.sh), where os/dev/resolve-rpm-snapshot.sh verified the published one's
# signature, its provenance for this tree's package set and base, and its architecture, installed
# from image-rpms-ARCH's copy of it, which must be that digest; where the set is not published,
# this run's image-rpms-ARCH, unsigned, dated by its newest package signature rather than by when
# it was resolved, so a snapshot resolved again to the same packages builds the same layers. An
# action asks no registry for it: one that connects out is never served, and t keys an action by
# what those checks left, which a snapshot that didn't change leaves the same. RPMS_CREATED is the
# snapshot's clock. Loaded only for an action that installs from it (rpms_read=1); one that
# doesn't, such as the binaries' and the derived state's, is given only its name and that clock
# rather than gigabytes of packages to unpack into its storage.
rpms_read=1
rpms_snapshot() {
  local snapshot=/target/publish/rpm-snapshot/$arch built=/target/publish/rpms/$arch digest id
  digest=$(cat "$built/digest")
  [[ $(archive_digest "$built/image.oci.tar") == "$digest" ]] || die "$built/image.oci.tar is not the build $digest"
  if [[ -f $snapshot/rpms-ref ]]; then
    RPMS_REF=$(cat "$snapshot/rpms-ref")
    [[ $RPMS_REF =~ ^registry\.tilo\.so/tilo/rpms@sha256:[0-9a-f]{64}$ ]] || die "unexpected snapshot $RPMS_REF"
    [[ ${RPMS_REF##*@} == "$digest" ]] || die "image-rpms-$arch left $digest, not the published snapshot $RPMS_REF"
    RPMS_CREATED=$(created "$built/image.oci.tar")
    if [[ $rpms_read == 1 ]]; then
      # Under its published name, so FROM ${RPMS_REF} finds it by digest here and pulls nothing.
      id=$(podman pull -q "oci-archive:$built/image.oci.tar")
      podman tag "$id" registry.tilo.so/tilo/rpms:given
      [[ $(podman image inspect --format '{{.Digest}}' "$RPMS_REF") == "$digest" ]] \
        || die "the copy of $RPMS_REF did not load under its digest"
    fi
  else
    [[ -f $snapshot/unpublished ]] || die "$snapshot names no snapshot: neither rpms-ref nor unpublished"
    RPMS_CREATED=$(cat "$built/epoch")
    [[ $RPMS_CREATED =~ ^[1-9][0-9]*$ ]] || die "image-rpms-$arch left no clock in $built/epoch"
    RPMS_REF=localhost/tilo-rpms:$(cat "$snapshot/unpublished")-$arch
    if [[ $rpms_read == 1 ]]; then
      id=$(podman pull -q "oci-archive:$built/image.oci.tar")
      podman tag "$id" "$RPMS_REF"
    fi
    export TILO_RPMS_TRUST=unsigned
    printf 'no published RPM snapshot for this package set: installing from image-rpms-%s, unsigned\n' "$arch"
  fi
  export RPMS_REF
}

# The creation time, in seconds, of the image in OCI layout directory or archive $1: the clock
# os/dev/image-epoch.sh reads from the registry, read from the copy the action was given.
created() {
  local when
  when=$(python3 -I - "$1" <<'PY'
import json, os, sys, tarfile
path = sys.argv[1]
if os.path.isdir(path):
    def read(name):
        with open(os.path.join(path, name), "rb") as f:
            return f.read()
else:
    archive = tarfile.open(path, "r:")
    def read(name):
        return archive.extractfile(name).read()
def blob(digest):
    return json.loads(read("blobs/sha256/" + digest.split(":", 1)[1]))
[manifest] = json.loads(read("index.json"))["manifests"]
print(blob(blob(manifest["digest"])["config"]["digest"])["created"])
PY
) || die "could not read the creation time of $1"
  date -u -d "$when" +%s
}

# Whether layer NAME's piece, given the stages it is given as images, installs from the RPM
# snapshot: its Containerfile, with the helpers it builds, names the snapshot's stage.
reads_rpms() {
  python3 -I - "$1" <<'PY'
import sys
sys.path.insert(0, "tools/ci/os")
import pieces
name = sys.argv[1]
image = next((i for i in pieces.plan().get("image", []) if i["name"] == name), None)
action = image or pieces.layer(name)
given = {g.split(":", 1)[1] for g in action.get("given", []) if ":" in g}
if not image and not action.get("scratch"):
    given.add(pieces.parent(name))
refs = pieces.references(pieces.containerfile(name, given))
sys.exit(0 if refs & {"rpms", "${RPMS_REF}"} else 1)
PY
}

# Everything build-image.sh needs that the run decides: the pins, the clock, the keys.
build_env() {
  . os/base-snapshot.env
  export BASE_REF
  rpms_snapshot
  kernel_env
  # One clock for every layer: the newest of the base's and the snapshot's creation, never
  # the commit's, so builds of different commits make the same bytes of the same inputs. The
  # base's is read from os-base-ARCH's copy of it, as the snapshot's is from image-rpms-ARCH's.
  SOURCE_DATE_EPOCH=$(created "$os/base/oci")
  if (( RPMS_CREATED > SOURCE_DATE_EPOCH )); then SOURCE_DATE_EPOCH=$RPMS_CREATED; fi
  export SOURCE_DATE_EPOCH
  # build-image.sh resolves the generation for the pieces that seal one (from the published
  # series, which may be empty yet); the others ask for none.
  export TILO_ALLOW_EMPTY_SERIES=1
  export TILO_IMAGE_ONLY=1 TILO_WITH_BROWSER=${TILO_WITH_BROWSER:-1} TILO_OUTPUT=$scratch/os-output TMPDIR=/var/tmp
  export TILO_REQUIRE_PCR_PREDICTION=0
  if [[ $flavour == release ]]; then
    export TILO_RUST_LTO=thin TILO_OFFICIAL_REGISTRY_OWNER_PUBKEY=$(publication TILO_OFFICIAL_REGISTRY_OWNER_PUBKEY)
  else
    export TILO_RUST_LTO=off TILO_OFFICIAL_REGISTRY_OWNER_PUBKEY=$dev_owner_key
  fi
  # The pinned external assets are the outputs of the os-assets-* checks the action needs.
  export TILO_ASSET_OFFLINE=1
}

# What a board layer builds with besides: the board's firmware, staged where the pieces bind it
# from, its profile, its update origin and the generation of its own series.
board_env() {
  bash "$repo_root/tools/ci/publish/board-firmware.sh" "$board"
  local repository
  repository=$(python3 -I os/dev/hardware_profile.py --release-repository "$board")
  TILO_TARGET_IMGREF=$repository:$board-$(git rev-parse --verify HEAD) \
    || die 'a board release names its commit: git = true'
  export TILO_HARDWARE_PROFILE=$board TILO_TARGET_IMGREF
  # Only the image's rootfs piece seals the generation. Earlier layers use
  # build-image.sh's unread marker and need no live generation lookup.
  if [[ $1 == image ]]; then
    TILO_GENERATION=$(bash os/dev/board-generation.sh "$board")
    export TILO_GENERATION
  fi
}

# An image layout into podman's storage; its id.
load() {
  podman pull -q "oci:$1"
}

# The image of the fragments' layers, loaded; its id. A view of them in scratch, its blobs
# links to the fragments' own (on the step's read-only outputs disk, which a copy would
# duplicate onto the step's own), loaded into podman's storage.
load_composition() {
  local dir
  dir=$(mktemp -d "$scratch/compose.XXXXXX")
  python3 -I tools/ci/os/oci_layers.py view "$dir" "$@" >&2
  load "$dir/oci"
}

# The fragments of every layer below NAME (the base first), in order.
fragments_below() {
  local name=$1 l
  echo "$os/base/oci"
  for l in $(layers_in_order); do
    [[ $l == "$name" ]] && return 0
    fragment_dir "$l"
  done
  die "no layer $name in os/image/layers.toml"
}

# The fragments of every layer up to and including NAME.
fragments_through() {
  fragments_below "$1"
  fragment_dir "$1"
}

# A layer over others is dated as they are: by the clock the layer below it was built with (its
# org.tilo.source-date-epoch label), not by one read again from this run's RPM snapshot. The
# snapshot is dated when it was resolved, and t serves the layers below by their keys, which a
# snapshot built again under the same key with a later date doesn't change: a layer dated anew
# then stamped its packages' install times after those of the layers it builds on, and the
# image's checks (tilo-verify-rpm-files) found no package installed at its clock. So every layer
# of an image takes the clock of the bottom one, which read it from the snapshot it installed.
below_dated() {
  local epoch
  epoch=$(python3 -I - "$below" <<'PY'
import sys
sys.path.insert(0, "tools/ci/os")
import oci_layers
labels = oci_layers.image_of_layout(sys.argv[1])[1].get("config", {}).get("Labels") or {}
print(labels.get("org.tilo.source-date-epoch", ""))
PY
) || die "could not read the clock of the layers below"
  [[ -z $epoch ]] && return 0
  [[ $epoch =~ ^[1-9][0-9]*$ ]] || die "the layers below carry no clock but '$epoch'"
  if [[ $epoch != "$SOURCE_DATE_EPOCH" ]]; then
    printf 'dated %s as the layers below it (SOURCE_DATE_EPOCH=%s), not %s from this run'"'"'s snapshot\n' \
      "$name" "$epoch" "$SOURCE_DATE_EPOCH"
  fi
  export SOURCE_DATE_EPOCH=$epoch
}

# Build TARGET of NAME's Containerfile through build-image.sh, given GIVEN (stage names) as
# images; tagged $image.
build_target() {
  local name=$1 target=$2 given=$3 file
  file=$scratch/$name.Containerfile
  python3 -I tools/ci/os/pieces.py containerfile "$name" --given "$given" > "$file"
  # The build context of that Containerfile: the files it reads from the tree, at their paths,
  # and nothing else (os/dev/build-context.py). t keys a step by every file it reads, and podman
  # given the whole checkout as its context reads more of it than the pieces copy, so a change
  # anywhere in the tree built every layer again, to the same bytes. A step whose Containerfile
  # copies nothing from the tree (the kernel, built from an image it is given) gets an empty
  # context.
  python3 -I os/dev/build-context.py "$file" --epoch "$SOURCE_DATE_EPOCH" \
    --dest "$scratch/$name-context" \
    || die "could not stage the build context of $name"
  # Its lines stamped with the seconds since the build began: a layer's build is one podman
  # build of many stages, and its own output names no times.
  TILO_IMAGE=$image TILO_LAYER_TARGET=$target TILO_CONTAINERFILE=$file \
    TILO_BUILD_CONTEXT=$scratch/$name-context \
    TILO_LAYER_ARGS="${layer_args[*]}" bash os/dev/build-image.sh 2>&1 \
    | { local line; while IFS= read -r line; do printf '[+%ss] %s\n' "$((SECONDS - phase_started))" "$line"; done; }
}

cmd_base() {
  . os/base-snapshot.env
  rm -rf "$out/oci"
  mkdir -p "$out"
  # This machine's image of the base, its digest as the registry has it: its layers are
  # the blobs every image built on it shares.
  skopeo copy --quiet --preserve-digests --override-arch "$(oci_arch)" "docker://$BASE_REF" "oci:$out/oci:tilo"
  printf 'base %s for %s\n' "$BASE_REF" "$(oci_arch)"
}

oci_arch() {
  case $arch in
    x86_64) echo amd64 ;;
    aarch64) echo arm64 ;;
    *) die "no image for $arch" ;;
  esac
}

# What action NAME's piece is given as images (other actions' images, and compositions of
# layers), as build contexts in layer_args, their stages in `given`; and the compiled tree.
given="" components=0
load_given() {
  local entry what stage id frags
  # The pinned assets are the asset cache itself, bound where the pieces mount them, not the
  # external-assets stage, which copies the whole cache in: a step reads only the assets it
  # opens, which the os-assets-* checks it needs restore.
  mkdir -p "$repo_root/os/external-assets/cache"
  layer_args+=(--build-context "external-assets=$repo_root/os/external-assets/cache")
  given+=external-assets,
  for entry in $(layer_field "$1" given); do
    case $entry in
      compiled | compiled-apps | compiled-image)
        case $entry in
          compiled) export TILO_COMPILED=$os/$compiled ;;
          *) export TILO_COMPILED=$os/$compiled-${entry#compiled-} ;;
        esac
        # A compile that keeps its build directory leaves the browser's engine to its own
        # check (os-chromium-ARCH), which this action needs then.
        if [[ ! -d $TILO_COMPILED/chromium-engine && -d $os/chromium/chromium-engine ]]; then
          export TILO_CHROMIUM_ENGINE=$os/chromium
        fi
        # The language runtimes the app set names, each staged by its own check
        # (runtime-package-<name>-ARCH), which this action needs then.
        if [[ -d $os/runtime-packages ]]; then
          export TILO_LANGUAGE_RUNTIMES=$os/runtime-packages
        fi
        continue ;;
      os-fonts)
        # The boot theme and the runtime both mount /out/fonts. The
        # standalone Containerfile builds this stage from the same catalog.
        layer_args+=(--build-context "os-fonts=/target/os/fonts")
        given+=os-fonts,
        continue ;;
      component-files)
        [[ -n ${TILO_COMPILED:-} ]] || die "component-files is installed from the compiled tree: give compiled before it"
        components=1
        given+=component-files,
        continue ;;
      *:*) what=${entry%%:*} stage=${entry#*:} ;;
      *) die "unknown given $entry in os/image/layers.toml" ;;
    esac
    if [[ -d $(image_dir "$what")/$stage/oci ]]; then
      id=$(load "$(image_dir "$what")/$stage/oci")
    elif [[ -d $(fragment_dir "$what")/also/$stage/oci ]]; then
      id=$(load "$(fragment_dir "$what")/also/$stage/oci")
    elif [[ -f $(fragment_dir "$what")/full/oci/index.json ]]; then
      id=$(load "$(fragment_dir "$what")/full/oci")
    else
      mapfile -t frags < <(fragments_through "$what")
      id=$(load_composition "${frags[@]}")
    fi
    layer_args+=(--build-context "$stage=container-image://$id")
    given+=$stage,
  done
}

cmd_image() {
  local name=$1
  guest_devices
  reads_rpms "$name" || rpms_read=0
  build_env
  load_given "$name"
  # The stages FROM ${BASE_REF} build on the base as its layout has it, not pulled again.
  podman tag "$(load "$os/base/oci")" localhost/tilo-base:pinned
  layer_args+=(--build-arg BASE_REF=localhost/tilo-base:pinned)
  if [[ $flavour == dev ]]; then
    printf '{"secret_key_hex":"%s"}\n' "$dev_owner_secret" > "$scratch/publisher.json"
    publisher_secrets "$scratch/publisher.json" "$scratch/publisher.json" "$scratch/publisher.json"
  elif [[ $name == payload && ${2:-} == preview ]]; then
    # Only the isolated preview action can use the disposable publisher.
    # Pull the native child of the same two-platform archive we would publish.
    local runtime
    runtime=$(podman pull -q --arch "$(oci_arch)" oci-archive:/target/publish/env-runtime/preview-image/image.oci.tar)
    export ENV_RUNTIME_REF=localhost/tilo-env-runtime:preview
    podman tag "$runtime" "$ENV_RUNTIME_REF"
    layer_args+=(--build-arg TILO_REQUIRE_ENV_RUNTIME=1)
  elif [[ $name == payload ]]; then
    # Both release payloads consume the same Cosign-verified index. Podman
    # selects its native child by platform when it pulls the pinned digest.
    ENV_RUNTIME_REF=$(cat "${TILO_OS_ROOT:-/target/os}/release-runtime/runtime-ref")
    [[ $ENV_RUNTIME_REF =~ ^registry\.tilo\.so/tilo/env-runtime@sha256:[0-9a-f]{64}$ ]] \
      || die "os-release-runtime returned an invalid digest pin"
    export ENV_RUNTIME_REF
    layer_args+=(--build-arg TILO_REQUIRE_ENV_RUNTIME=1)
  fi
  if [[ ${2:-} == pair ]]; then
    . os/image/release-payload.sh
    pack_release_pair
  else
    export_targets "$name" "$out"
  fi
}

publisher_secrets() {
  layer_args+=(--secret "id=publisher_identity,src=$1"
               --secret "id=runtime_publisher_identity,src=$2"
               --secret "id=browser_publisher_identity,src=$3")
}

export_targets() {
  local name=$1 out=$2 target
  for target in $(layer_field "$name" targets); do
    image=localhost/tilo-image:$name-$target
    phase "build-$target"
    build_target "$name" "$target" "$given"
    rm -rf "$out/$target"
    mkdir -p "$out/$target"
    phase "export-$target"
    podman push -q --compression-format gzip --force-compression "$image" "oci:$out/$target/oci:tilo"
    printf '%s: %s\n' "$target" "$(podman image inspect --format '{{.Digest}}' "$image")"
  done
}

cmd_layer() {
  local name=$1 target piece parent id inputs built also layers
  target=$(layer_field "$name" target)
  piece=$(layer_field "$name" piece)
  guest_devices
  reads_rpms "$name" || rpms_read=0
  build_env
  # Only trust and the final image read a particular board or commit.
  if [[ -n $platform && $name == kernel ]]; then
    layer_args+=(--build-arg "TILO_KERNEL_PLATFORM=$platform")
  fi
  if board_layer "$name"; then board_env "$name"; fi
  phase load-given
  load_given "$name"
  # What it builds over: every layer below it, as one image under the name its piece
  # builds FROM. The bottom piece builds FROM ${BASE_REF}: the base, loaded from its layout.
  phase load-below
  local below=-
  if [[ $(layer_field "$name" scratch) != true ]]; then
    parent=$(python3 -I tools/ci/os/pieces.py parent "$name")
    mapfile -t frags < <(fragments_below "$name")
    # The layer below left the image through it as one layout (full/, below): loaded as it is,
    # its layers are the ones a node's shared store of layouts already holds unpacked.
    if [[ -f ${frags[-1]}/full/oci/index.json ]]; then
      below=${frags[-1]}/full
    else
      below=$scratch/below
      rm -rf "$below"
      python3 -I tools/ci/os/oci_layers.py view "$below" "${frags[@]}"
    fi
    id=$(load "$below/oci")
    if [[ $parent == '${BASE_REF}' ]]; then
      podman tag "$id" localhost/tilo-base:pinned
    else
      layer_args+=(--build-context "$parent=container-image://$id")
      given+=$parent,
      # Helper stages FROM ${BASE_REF} build on the base as its layout has it, not pulled
      # from the registry again: its layers are the bottom of what was just loaded.
      podman tag "$(load "$os/base/oci")" localhost/tilo-base:pinned
    fi
    layer_args+=(--build-arg BASE_REF=localhost/tilo-base:pinned)
    below=$below/oci
    below_dated
  else
    # The helper stages FROM ${BASE_REF} build on the base as its layout has it.
    id=$(load "$os/base/oci")
    podman tag "$id" localhost/tilo-base:pinned
    layer_args+=(--build-arg BASE_REF=localhost/tilo-base:pinned)
  fi
  if [[ $components == 1 ]]; then
    phase components
    # Sourced only here: every action of the OS runs this script, and an edit of what only
    # the image layer does keys no other.
    . os/image/install-components.sh
    install_components
  fi
  image=localhost/tilo-layer:$name
  phase build
  build_target "$name" "$target" "$given"
  phase push
  built=$scratch/built
  python3 -I tools/ci/os/oci_layers.py export "$image" "$below" "$built"
  phase take
  # Its key, kept with its layers: the digest of every file its piece reads.
  inputs=$scratch/inputs.json
  mapfile -t globs < <(python3 -I tools/ci/os/pieces.py inputs "$name" --given "$given")
  # The component-files stage it made itself reads what that stage's piece copies.
  if [[ $components == 1 ]]; then
    mapfile -t -O "${#globs[@]}" globs < <(python3 -I - <<'PY'
import sys
sys.path.insert(0, "tools/ci/os")
import pieces
print("\n".join(pieces.inputs_of_text(pieces.helper("component-files"))))
PY
)
  fi
  python3 -I tools/ci/os/oci_layers.py inputs "${globs[@]}" > "$inputs"
  rm -rf "$out"
  python3 -I tools/ci/os/oci_layers.py take "$below" "$built" "$out" "$name" "$inputs"
  rm -rf "$built"
  # The image through this layer as one full layout in OUT/full: the base's and every layer's
  # blobs as their fragments hold them, in the same order, so the layer above loads it as it
  # is. Layers shared this way keep their chain IDs from step to step, which is what lets a node
  # that keeps the layouts' layers unpacked hand them over instead of unpacking them again. The
  # top layer has none above it; os-image-ARCH composes the whole image.
  read -ra layers <<<"$(layers_in_order)"
  if [[ $name != "${layers[-1]}" ]]; then
    phase full
    mapfile -t frags < <(fragments_below "$name")
    python3 -I tools/ci/os/oci_layers.py compose "$out/full" "${frags[@]}" "$out" >/dev/null
  fi
  # Stages the actions above read beside the layers (the binaries' packing for the derived
  # state), from the same build's cache.
  phase also
  for also in $(layer_field "$name" also); do
    image=localhost/tilo-layer:$name-$also
    build_target "$name" "$also" "$given"
    mkdir -p "$out/also/$also"
    podman push -q --compression-format gzip --force-compression "$image" "oci:$out/also/$also/oci:tilo"
  done
}

cmd_compose() {
  local frags=() l
  frags+=("$os/base/oci")
  for l in $(layers_in_order); do frags+=("$(fragment_dir "$l")"); done
  . os/base-snapshot.env
  # The desktop's programs over the layers, dated as the top one is (by the clock of the layers
  # below it, below_dated), as the image layer dates every file it installs.
  SOURCE_DATE_EPOCH=$(python3 -I - "${frags[-1]}" <<'PY'
import sys
sys.path.insert(0, "tools/ci/os")
import oci_layers
labels = (oci_layers.load_fragment(sys.argv[1]).get("config") or {}).get("config", {}).get("Labels") or {}
print(labels.get("org.tilo.source-date-epoch", ""))
PY
) || die "could not read the clock of the image's top layer"
  [[ $SOURCE_DATE_EPOCH =~ ^[1-9][0-9]*$ ]] || die "the image's top layer carries no clock but '$SOURCE_DATE_EPOCH'"
  export SOURCE_DATE_EPOCH TILO_COMPILED=$os/$compiled
  # The daemon and session this image lays in must be release builds. A development daemon lists
  # its own device key beside the system's app publishers, which is the state the system
  # Settings' grant in a development state rests on. Each carries the developer-override state it
  # was built with as the token it prints in `--version`; the check reads it from the bytes laid
  # in, and a missing binary or an unreported state fails too
  # (os/scripts/check-release-binaries.sh).
  bash "$repo_root/os/scripts/check-release-binaries.sh" "$TILO_COMPILED" \
    || die 'the image lays in a daemon or session built for development'
  . os/image/install-components.sh
  desktop_programs "$scratch/desktop-programs"
  frags+=("$scratch/desktop-programs")
  rm -rf "$out"
  mkdir -p "$out"
  python3 -I tools/ci/os/oci_layers.py compose "$out" "${frags[@]}"
  rm -rf "$scratch/desktop-programs"
}

# Run each action in a fresh process, using the same paths its consumers
# resolve in the distributed build. Extensions are separate downloads.
rebuild_shared_layers() {
  local name images layers layer_platform
  images=$(python3 -I -c '
import tomllib
with open("os/image/layers.toml", "rb") as source:
    print(" ".join(i["name"] for i in tomllib.load(source)["image"] if not i.get("extension")))')
  bash os/image/build-layer.sh base "$arch" "$os/base"
  for name in $images; do
    # The independent payload is already packed with its own cold binaries.
    [[ $name != payload ]] || continue
    bash os/image/build-layer.sh image "$name" "$arch" "$(image_dir "$name")"
  done
  layers=$(layers_in_order)
  for name in $layers; do
    [[ $(layer_field "$name" board) != true ]] || break
    layer_platform=
    if [[ $(layer_field "$name" platform) == true ]]; then layer_platform=$platform; fi
    TILO_OS_PLATFORM=$layer_platform bash os/image/build-layer.sh layer "$name" "$arch" "$(fragment_dir "$name")"
  done
}

cmd_rebuild() {
  local name layers shared
  [[ $flavour == release && -n ${TILO_OS_ROOT:-} ]] || die "rebuild needs a separate release build directory"
  layers=$(layers_in_order)
  if [[ -n $board ]]; then
    # Only the second build supplies these inputs. Never fall back to the
    # primary image's layers, even when the independent job is missing.
    shared=/target/os/rebuilt-$platform/$arch
    for name in base tools layers platform-layers; do
      [[ -d $shared/$name ]] || die "missing independent $platform build: $shared/$name"
      ln -sT "$shared/$name" "$os/$name"
    done
  else
    rebuild_shared_layers
  fi
  ln -sT "/target/os/$arch/recompiled-payload" "$(image_dir payload)"
  for name in $layers; do
    [[ $(layer_field "$name" board) == true ]] || continue
    bash os/image/build-layer.sh layer "$name" "$arch" "$(fragment_dir "$name")"
  done
  bash os/image/build-layer.sh compose "$arch" "$out"
}

layer_args=()
flavour=${TILO_OS_FLAVOUR:-dev}
case $flavour in
  dev) compiled=compiled ;;
  release) compiled=compiled-release ;;
  *) die "TILO_OS_FLAVOUR is dev or release, not $flavour" ;;
esac
platform=${TILO_OS_PLATFORM:-}
board=${TILO_OS_BOARD:-}
if [[ -n $board ]]; then
  [[ $flavour == release ]] || die "a board's image is built only for its release: TILO_OS_FLAVOUR=release"
  platform=$(python3 -I os/dev/hardware_profile.py --release-platform "$board")
  board_arch=$(python3 -I os/dev/hardware_profile.py --release-architecture "$board")
  case $1 in
    base|compose|rebuild) requested_arch=$2 ;;
    image|layer) requested_arch=$3 ;;
    *) die "unknown board build action: $1" ;;
  esac
  [[ $board_arch == "$requested_arch" ]] || die "$board requires a native $board_arch image"
elif [[ -n $platform ]]; then
  [[ $flavour == release && $1 == layer && $3 == aarch64 && $(layer_field "$2" platform) == true ]] \
    || die "a platform alone can only build shared ARM64 release layers"
fi
[[ -z $platform || $platform == snapdragon ]] || die "unknown OS platform: $platform"
case ${1:-} in
  rebuild-platform)
    arch=${2:?} platform=${3:?}
    [[ $flavour == release && $arch == aarch64 && $platform == snapdragon ]] || die "unknown release platform: $platform for $arch"
    export TILO_OS_ROOT=/target/os/rebuilt-$platform
    os=$TILO_OS_ROOT/$arch
    rebuild_shared_layers ;;
  rebuild) arch=${2:?} out=${3:?} os=${TILO_OS_ROOT:?}/$arch; cmd_rebuild ;;
  base) arch=${2:?} out=${3:?} os=${TILO_OS_ROOT:-/target/os}/$arch; cmd_base ;;
  release-payload|preview-payload)
    arch=${2:?}
    [[ $flavour == release && -z $board && $(uname -m) == "$arch" ]] || die "payload needs native release binaries"
    os=/target/os/$arch
    if [[ $1 == release-payload ]]; then
      cmd_image payload pair
    else
      out=$os/preview-payload
      cmd_image payload preview
    fi ;;
  image) arch=${3:?} out=${4:?} os=${TILO_OS_ROOT:-/target/os}/$arch; cmd_image "${2:?}" ;;
  layer) arch=${3:?} out=${4:?} os=${TILO_OS_ROOT:-/target/os}/$arch; [[ $(uname -m) == "$arch" ]] || die "the $arch layers build natively"; cmd_layer "${2:?}" ;;
  compose) arch=${2:?} out=${3:?} os=${TILO_OS_ROOT:-/target/os}/$arch; cmd_compose ;;
  *) die "usage: build-layer.sh rebuild ARCH OUT | base ARCH OUT | release-payload ARCH | preview-payload ARCH | image NAME ARCH OUT | layer NAME ARCH OUT | compose ARCH OUT" ;;
esac
