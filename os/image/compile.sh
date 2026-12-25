#!/usr/bin/env bash
# The OS's compiled tree: every binary, thin app, runtime library and native
# helper the image ships, compiled in the OS builder image (os/image/builder:
# the pinned base and the frozen RPM snapshot with the toolchains, so what it
# links runs on the image) into OUT, as os/components.toml reads it. No image
# build compiles: this runs as an ordinary build action, with the compiler
# cache, warm build directories and keys every other build of the workspace has.
#
# usage: compile.sh [--cold] [--boot] OUT | --dev OUT | --chromium OUT | --apps FROM OUT | --image FROM OUT
#   CARGO_TARGET_DIR   the build directory (default target/)
#   TILO_RUST_LTO      thin (published images) or off (integration and development)
#   TILO_WITH_BROWSER  1 to build the browser's engine host, 0 not to
#   TILO_APP_SOURCES   `apart` stages the image collection from the checkout in --apps
#   TILO_BOOT_GREETER  `apart` leaves the initramfs's greeter (`--boot`) out of OUT, for
#                      an image build given it beside the tree (os/image/build-layer.sh)
#   TILO_CHROMIUM_ENGINE  what `--chromium` left: the engine taken from there
#                      instead of built again; `apart` leaves it out of OUT, for an
#                      image build given it beside the tree (os/dev/build-image.sh)
#   TILO_GITHUB_ASSET_CACHE  the checksum-pinned external assets (default
#                      os/external-assets/cache), for the CEF distribution
#   TILO_APP_COLLECTION  the collection in dist/apps/app-collections.toml whose
#                      apps this image ships (default `image`, or `default` for a
#                      build given a prebuilt app collection); its plan is
#                      written to OUT/app-plan.json for the packing stage
#
# The compiler cache is the one the caller gives: t's, through RUSTC_WRAPPER and
# its endpoint, as every build t runs gets it; else, with TILO_COMPILER_CACHE=local,
# sccache over SCCACHE_DIR, which os/dev/build-image.sh keeps between local builds;
# TILO_COMPILER_CACHE=off compiles with none and refuses any it is given.
set -euo pipefail

# Release and reproduction run in separate t sandboxes. Use identical
# absolute paths (Rust and CEF embed them) and identical compiler wrappers
# (Cargo hashes them into the runtime). Never accept an existing build.
release_config=()
cold=0
if [[ ${1:-} == --cold ]]; then
  cold=1
  shift
  unset RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER T_COMPILE_CACHE T_COMPILE_CACHE_TOKEN
  export TILO_COMPILER_CACHE=off CARGO_TARGET_DIR=/target
  if [[ ${1:-} == --boot ]]; then
    mkdir /target/initrd
  else
    # Splitting Canvas across codegen units gave the same functions
    # different ThinLTO suffixes in tilolang-process's symbol table.
    release_config=(--config profile.release.package.tilo-canvas-engine.codegen-units=1)
    mkdir /target/release /target/thin-app
    if [[ -z ${TILO_CHROMIUM_ENGINE:-} ]]; then
      mkdir /target/cef-sdk /target/chromium-build /target/chromium
    fi
  fi
fi

# The browser's engine host and its runtime tree (scripts/browser/build-host.py) into
# DEST/chromium-engine, built in WORK from the pinned CEF SDK in ASSETS.
chromium_engine() {
  local dest=$1 work=$2 assets=$3 cef_platform cef_version
  case "$(uname -m)" in
    x86_64) cef_platform=linux64 ;;
    aarch64) cef_platform=linuxarm64 ;;
    *) echo "no Chromium engine for $(uname -m)" >&2; return 1 ;;
  esac
  cef_version="$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["chromium_version"])' scripts/browser/cef-lock.json)" \
    && python3 -I scripts/browser/build-host.py --platform "$cef_platform" \
         --sdk-archive "$assets/cef-${cef_version}-${cef_platform}-minimal.tar.bz2" \
         --runtime "$dest"/chromium-engine --work "$work" --jobs "${TILO_CARGO_BUILD_JOBS:-$(nproc)}" \
    && test -x "$dest"/chromium-engine/chromium/tilo-chromium-host
}

# --chromium: the browser's engine alone, which changes with its own sources, not with the
# workspace's; a compile given it (TILO_CHROMIUM_ENGINE) takes it as it is.
if [[ ${1:-} == --chromium ]]; then
  out=${2:?usage: compile.sh --chromium OUT}
  mkdir -p "$out"
  out=$(cd "$out" && pwd)
  export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$(pwd)/target} LC_ALL=C.UTF-8 TZ=UTC CARGO_INCREMENTAL=0 SOURCE_DATE_EPOCH=0
  chromium_engine "$out" "$CARGO_TARGET_DIR" "${TILO_GITHUB_ASSET_CACHE:-$(pwd)/os/external-assets/cache}"
  exit 0
fi
# The initramfs's greeter (OUT/tilo-greeter-boot). The release build resolves features for the
# whole workspace through workspace-hack, which hands the greeter the media stack other members
# enable. This copy (profile `initrd`) links the empty os/initrd/workspace-hack instead, so it
# takes only what its own manifests name and every boot unpacks no GStreamer or PipeWire. The
# resolve that build writes to Cargo.lock is put back after it. It links as its profile says (fat
# LTO, one codegen unit), which keeps it within the initramfs's budget, not with the release
# build's thin LTO; an image linked without LTO (TILO_RUST_LTO=off) links it without LTO too.
boot_greeter() {
  local dest=$1 lock lto=fat units=1 status=0
  [ "${TILO_RUST_LTO:-thin}" = off ] && lto=off units=16
  lock=$(mktemp "${TMPDIR:-/tmp}/tilo-boot-lock.XXXXXX")
  cp Cargo.lock "$lock"
  CARGO_PROFILE_INITRD_LTO=$lto CARGO_PROFILE_INITRD_CODEGEN_UNITS=$units \
    cargo build --profile initrd -p greeter --bin tilo-greeter \
      --config 'patch.crates-io.workspace-hack.path="os/initrd/workspace-hack"' || status=$?
  cp "$lock" Cargo.lock
  rm -f "$lock"
  [ "$status" = 0 ] || return "$status"
  cp "$CARGO_TARGET_DIR"/initrd/tilo-greeter "$dest"/tilo-greeter-boot
}

# --boot: the initramfs's greeter alone, a build of its own resolve that shares nothing with the
# release build's but the compiler cache, so it runs beside that build rather than after it.
if [[ ${1:-} == --boot ]]; then
  out=${2:?usage: compile.sh --boot OUT}
  mkdir -p "$out"
  out=$(cd "$out" && pwd)
  export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$(pwd)/target} LC_ALL=C.UTF-8 TZ=UTC CARGO_INCREMENTAL=0 SOURCE_DATE_EPOCH=0
  boot_greeter "$out"
  exit 0
fi
# --dev: the development components instead (os/scripts/install-components.py --dev names them,
# with their dev features), for the dev image (os/Containerfile.dev).
if [[ ${1:-} == --dev ]]; then
  out=${2:?usage: compile.sh --dev OUT}
  mkdir -p "$out"
  out=$(cd "$out" && pwd)
  export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$(pwd)/target} LC_ALL=C.UTF-8 TZ=UTC CARGO_INCREMENTAL=0 SOURCE_DATE_EPOCH=0
  : "${TILO_DEV_RUST_LTO:=off}"
  case "$TILO_DEV_RUST_LTO" in thin|off) ;; *) echo 'TILO_DEV_RUST_LTO must be thin or off' >&2; exit 1 ;; esac
  dev_cargo_args=$(python3 -I os/scripts/install-components.py --dev --dry-run --format cargo)
  dev_bins=$(python3 -I os/scripts/install-components.py --dev --dry-run --format bins)
  [[ -n $dev_cargo_args && -n $dev_bins ]] || { echo 'install-components.py names no dev components' >&2; exit 1; }
  printf 'dev image build: cargo build --release %s\n' "$dev_cargo_args"
  # The build directory is trusted as for the image's own compile (TILO_CARGO_FRESHNESS,
  # below). Under t (`cargo`, the default) a job's sources are stamped newer wherever they
  # changed, and hashing every file would make the whole checkout this step's reads, so any
  # commit would run it again. A kept target directory fed a tree whose times were rewritten or
  # kept from the checkout asks for `content`.
  : "${TILO_CARGO_FRESHNESS:=cargo}"
  dev_built_sources="$CARGO_TARGET_DIR/.tilo-built-sources-dev"
  case "$TILO_CARGO_FRESHNESS" in
    cargo) ;;
    clean) cargo clean --release ;;
    content) sh os/scripts/cargo-freshness.sh "$(pwd)" "$dev_built_sources" || cargo clean --release ;;
    *) echo 'TILO_CARGO_FRESHNESS must be cargo, clean or content' >&2; exit 1 ;;
  esac
  # The image compile's settings without LTO (16 codegen units, no line tables, which the
  # release profile strips from what it links anyway), so the crates both build come from
  # one compiler cache entry, and the shell, rebuilt by most changes, compiles in parallel.
  # shellcheck disable=SC2086
  CARGO_PROFILE_RELEASE_LTO=$TILO_DEV_RUST_LTO \
  CARGO_PROFILE_RELEASE_CODEGEN_UNITS=$([ "$TILO_DEV_RUST_LTO" = off ] && echo 16 || echo 8) \
  CARGO_PROFILE_RELEASE_DEBUG=0 \
    bash tools/ci/measure.sh "dev cargo" -- cargo build --release $dev_cargo_args
  if [ "$TILO_CARGO_FRESHNESS" = content ]; then sh os/scripts/cargo-freshness.sh --built "$dev_built_sources"; fi
  for b in $dev_bins; do cp "$CARGO_TARGET_DIR/release/$b" "$out/"; done
  os/scripts/trim-symbols.sh "$out"
  os/scripts/verify-elf-hardening.sh "$out"
  exit 0
fi

# A standalone build stages its own sources. The distributed release build
# runs the same steps when assembling the payload from its native programs.
plan_apps() {
  python3 -I tools/apps/app_release.py --collection "$1" > "$2/app-plan.json"
}

stage_app_sources() {
  local out=$1 app manifest f
  mkdir -p "$out/apps"
  # Every app may be a tilolang package, so no Rust app's manifest matches.
  for manifest in apps/*/tilo-app.toml; do
    [[ -e $manifest ]] || continue
    app=$(dirname "$manifest")
    install -D -m 0644 "$manifest" "$out/$app/tilo-app.toml"
    [[ ! -f $app/surface.json ]] || install -m 0644 "$app/surface.json" "$out/$app/surface.json"
  done
  # The tilolang packages, and the manifest of the runtime they run on: the packing
  # compiles each of them with `tilolang build`, which searches `apps/tl` for the
  # packages one uses, so every package's sources are staged, declared or not.
  if [[ -d apps/tl ]]; then
    cp -a --reflink=never apps/tl "$out/apps/"
  fi
  install -D -m 0644 crates/lang/tilolang-process/tilo-runtime.toml "$out/crates/lang/tilolang-process/tilo-runtime.toml"
  # The standard library the runtime carries keys its version (tools/apps/tilolang_packages.sh).
  for f in app.tl app.ids; do
    install -D -m 0644 "crates/lang/tilolang/std/$f" "$out/crates/lang/tilolang/std/$f"
  done
  python3 -I tools/apps/language_packs.py build . "$out/language-packs"
}

# --apps: of a compiled tree FROM, what the apps and their runtimes are packed from (the payload
# action of os/image/layers.toml): the thin apps, the runtime and its engines,
# the prebuilt apps, the packing tools and what the packing reads of the sources (the apps'
# manifests, the language packs, the product fonts), copied into OUT. A step of its own that t never
# caches, so the payload is keyed by these files' bytes rather than by the compile's key: a
# change that relinks only system programs leaves them as they were, and the payload is served.
# --image: of a compiled tree FROM, what the image layer installs (the image action of
# os/image/layers.toml), as os/image/install-components.sh selects it: every component's files
# but the desktop's programs (os/components.toml's desktop-binaries layer), which os-image-ARCH
# lays over the composed image. Like --apps, a step t never caches, so the image layer is keyed
# by these files' bytes: a change that relinks only desktop programs, or only apps, leaves them
# as they were, and the image layer is served.
if [[ ${1:-} == --image ]]; then
  from=${2:?usage: compile.sh --image FROM OUT} out=${3:?usage: compile.sh --image FROM OUT}
  rm -rf "$out"
  mkdir -p "$out"
  mapfile -t names < <(python3 -I - os/scripts/install-components.py os/components.toml <<'PY'
import importlib.util, sys
from pathlib import Path
spec = importlib.util.spec_from_file_location("install_components", sys.argv[1])
installer = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = installer
spec.loader.exec_module(installer)
manifest = installer.load_manifest(Path(sys.argv[2]))
entries = installer.select(manifest, [], True, [], True, skip_layers=["desktop-binaries"])
print("\n".join(sorted({e.source.split("/", 1)[0] for e in entries
                         if e.source and not e.source.startswith(("@", "/"))})))
PY
  )
  [[ ${#names[@]} -gt 0 ]] || { echo "compile.sh --image: os/components.toml installs nothing from a compiled tree" >&2; exit 1; }
  # A name the tree lacks is one install-components.py looks for beside it (the initramfs's
  # greeter, the browser's engine) or an optional file.
  for name in "${names[@]}"; do
    [[ ! -e $from/$name && ! -L $from/$name ]] || cp -a --reflink=auto "$from/$name" "$out/"
  done
  exit 0
fi

if [[ ${1:-} == --apps ]]; then
  from=${2:?usage: compile.sh --apps FROM OUT} out=${3:?usage: compile.sh --apps FROM OUT}
  rm -rf "$out"
  mkdir -p "$out"
  files=(libruntime_dylib.so runtime-engines
         tilo-runtime-bundle tilo-app-package app tilo-cli-shim)
  [[ ! -f $from/runtime-engines ]] || mapfile -t -O "${#files[@]}" files < "$from/runtime-engines"
  source_files=()
  if [[ -f $from/app-collection ]]; then
    plan_apps "$(<"$from/app-collection")" "$out"
    stage_app_sources "$out"
  else
    files+=(apps language-packs)
    source_files=(crates app-plan.json)
  fi
  # The tilolang packages the app plan names are built with `tilolang` and run by the
  # thin `tilolang-process` the packing bakes into their runtime bundle, whose manifest
  # (`crates/lang/tilolang-process/tilo-runtime.toml`) and standard library
  # (`crates/lang/tilolang/std`) name its version.
  for f in "${files[@]}" runtime-bundle-publisher.hex thin-apps prebuilt-apps prebuilt-runtime fonts "${source_files[@]}" \
      tilolang tilolang-std; do
    [[ -e $from/$f ]] || continue
    # On the build volume FICLONE can return ENOSPC for small files (even
    # font licences) despite room for a copy. GNU cp treats that as fatal
    # in auto mode. Clone the binaries and copy source and asset trees.
    case "$f" in
      apps|crates|fonts|language-packs) cp -a --reflink=never "$from/$f" "$out/" ;;
      *) cp -a "$from/$f" "$out/" ;;
    esac
  done
  for f in "$from"/libstd-*.so; do [[ ! -e $f ]] || cp -a "$f" "$out/"; done
  for f in "${files[@]}"; do [[ -e $out/$f ]] || { echo "compile.sh --apps: $from has no $f" >&2; exit 1; }; done
  # The plan says whether the payload packs any tilolang package, so a tree that
  # names one without the compiler that builds it is refused here rather than at
  # the packing, a whole payload build later.
  if [[ -f $out/app-plan.json ]] \
      && python3 -I -c 'import json,sys; sys.exit(0 if json.load(open(sys.argv[1])).get("tilolang") else 1)' \
           "$out/app-plan.json"; then
    for f in tilolang tilolang-std crates/lang/tilolang-process/tilo-runtime.toml \
        crates/lang/tilolang/std/app.tl crates/lang/tilolang/std/app.ids; do
      [[ -e $out/$f ]] \
        || { echo "compile.sh --apps: $from has no $f, which the app plan's tilolang packages are built and run with" >&2; exit 1; }
    done
    [[ -e $out/thin-apps/tilolang-process || -d $out/prebuilt-runtime/tilolang ]] \
      || { echo "compile.sh --apps: $from has no thin-apps/tilolang-process, which the app plan's tilolang packages run on" >&2; exit 1; }
  fi
  exit 0
fi
out=${1:?usage: compile.sh OUT | --dev OUT | --apps FROM OUT}
src=$(pwd)
mkdir -p "$out"
out=$(cd "$out" && pwd)
target=${CARGO_TARGET_DIR:-$src/target}
export CARGO_TARGET_DIR=$target
assets=${TILO_GITHUB_ASSET_CACHE:-$src/os/external-assets/cache}
scratch=${TMPDIR:-/tmp}
[[ -f Cargo.toml && -d crates ]] || { echo 'compile.sh runs at the repository root' >&2; exit 1; }
# Fixed locale and time zone, no incremental state: the same sources give the same bytes.
export LC_ALL=C.UTF-8 TZ=UTC CARGO_INCREMENTAL=0 SOURCE_DATE_EPOCH=0

# Compile the binaries the OS images need. Cache mounts persist cargo's
# registry + git checkouts (CARGO_HOME), the target dir, and the sccache store
# across rebuilds; a cache-mounted target/ isn't in any layer, so the binaries
# are cp'd to /out (outside the cache mount) in the same RUN for the final stage
# to COPY.
#
# Two CI guards (the image builds under buildkit, not just podman/buildah):
#  - The resolve comes from the tracked `Cargo.lock`, which is why that file is
#    committed: a fresh resolve picks incompatible transitive versions (iroh
#    pulls a pre-release ed25519-dalek that does not compile against current
#    `signature`), and the failure surfaces inside a dependency rather than
#    anywhere this image touches. `cargo build` (not --locked) still lets the
#    resolve adjust conservatively where a manifest here differs, while keeping
#    the good pins.
#  - Brace the trailing sccache stat so a failing `cargo build` fails the RUN
#    instead of being swallowed by `|| true` (which masked a cargo failure as a
#    confusing downstream "COPY --from /out: not found").
#
# The application set is read out of the workspace members rather than listed
# here. A hand-maintained list is how the image came to ship two GUI apps while
# the tree held forty-six: adding an app to the workspace and forgetting this
# file was silent. Deriving it means a new `apps/<name>/` is shipped by the
# build that follows it, and an empty match is a hard failure rather than an
# image with no apps. The browser is filtered out only when TILO_WITH_BROWSER=0
# leaves its engine out.
#
# `tilo-app-package-cli`, `package-actions` and `cli-shim` build the packaging tools:
# `tilo-app-package` packs those apps into the image-wide store below, and `app`
# installs them there and ships so the running system can install and remove
# packages of its own.
# Every media engine in this tree sits behind a cargo feature that is OFF by
# default, and deliberately so: `--shots`, the offline tests and CI must build
# without a GStreamer stack, a camera or a network. An image that takes those
# defaults is the one case where the trade-off is wrong — it ships a video
# player that synthesises frames instead of decoding them, a camera that cannot
# capture and clients whose
# network backends are compiled out. The features are named here so the image,
# and only the image, turns them on.
#
# Package-qualified (`<pkg>/<feature>`). The tapp applications and their
# versioned shared runtime are built together below: Rust dylib symbol names
# contain crate hashes, so separate Cargo invocations are not ABI-compatible.
#
# No app takes a `portal` feature, because none has one: `ui` compiles the host
# file chooser into every app on every build, including --shots. Asking for
# `video-editor/portal` is not a no-op — cargo refuses the whole invocation with
# "none of the selected packages contains these features", which fails the image
# build after the package install and the cold Rust compile have already run.
# os/tests/app_store.sh checks each pair against cargo metadata for that reason.
#
# Fat LTO with one codegen unit serialized the final links for roughly fifty
# binaries and made a warm image rebuild spend over an hour in this step.
# The image-only Cargo overrides below use thin LTO, retaining cross-crate
# optimization while allowing LLVM to use the runner cores. Eight codegen
# units also bound concurrent thin-LTO scratch data on the image runner.
# Other release artifacts keep the workspace's stricter profile unchanged.
#
# TILO_RUST_LTO says which of two the image takes: `thin`, the default and what
# every published image is built with, or `off`, for integration, dev and local
# builds. Thin LTO re-optimizes each binary's whole dependency graph at link
# time, which sccache cannot cache: a warm CI rebuild that hit the compiler
# cache for every object still spent fifteen minutes relinking. Without it a
# one-crate change relinks in seconds. The build scripts choose the value from
# what the build is for (os/dev/build-image.sh),
# and the image says which it got in its org.tilo.rust-lto label.
# How the build directory is trusted. `cargo` (the default) trusts cargo's own
# fingerprints: t's build directories come from build snapshots whose sources
# are stamped newer than what they were built from wherever they changed, so a
# one-crate change relinks only what uses it. `content` has
# os/scripts/cargo-freshness.sh mark exactly the sources whose contents changed
# newer than the cached target, for a target directory restored by a tool that
# rewrites times (a layer cache). `clean` empties the release and thin-app
# profiles first and the whole directory after: the independent reproduction
# of a publication, which must not build on anything earlier.

: "${TILO_CARGO_FRESHNESS:=cargo}"
: "${TILO_RUST_LTO:=thin}"
: "${TILO_WITH_BROWSER:=}"
: "${TILO_PREBUILT_APPS:=0}"
: "${TILO_PREBUILT_DESKTOP:=0}"
# The app set the image ships, as a collection in dist/apps/app-collections.toml:
# the release plans a collection the same way, and an image's is the apps the default
# collection names.
# A build given a prebuilt app collection (TILO_PREBUILT_APPS) ships exactly what
# that release packed, which is the `default` collection: it plans that one, so it
# builds neither the tilolang packages nor the compiler that builds them.
if [ "${TILO_PREBUILT_APPS:-0}" = 1 ]; then
  : "${TILO_APP_COLLECTION:=default}"
else
  : "${TILO_APP_COLLECTION:=image}"
fi
# Parallel jobs, when the caller sets them (os/dev/build-image.sh, by the memory a
# link takes); else cargo's own count, within the jobserver t gives every build.
: "${TILO_CARGO_BUILD_JOBS:=}"
# Debug info the release profile compiles (it strips debug info from the
# output either way, keeping the symbol table a crash log names functions
# from): 0 by default so rustc does not generate DWARF sections only to
# discard them.
: "${TILO_RUST_DEBUGINFO:=0}"
# 1 prints where each cargo build spent its time (cargo --timings).
: "${TILO_CARGO_TIMINGS:=}"
: "${TILO_REQUIRE_COMPILER_CACHE:=0}"
# `local` compiles through sccache over SCCACHE_DIR unless the caller gives a
# wrapper of its own (t's). `off` is the independent reproduction job of a
# publication: with no cache at all, a planted object in a shared cache makes the
# two builds differ. It runs no wrapper, and refuses compiler-cache settings.
: "${TILO_COMPILER_CACHE:=local}"
[[ -z $TILO_CARGO_BUILD_JOBS ]] || export CARGO_BUILD_JOBS=$TILO_CARGO_BUILD_JOBS

phase=rust-setup
started=$(date +%s)
build_phase() {
  local now
  now=$(date +%s)
  printf 'TILO_BUILD_TIMING phase=%s elapsed_seconds=%s exit_code=0\n' "$phase" "$((now - started))"
  phase=$1
  started=$now
}
trap 'status=$?; printf "TILO_BUILD_TIMING phase=%s elapsed_seconds=%s exit_code=%s\n" "$phase" "$(( $(date +%s) - started ))" "$status"; command -v sccache >/dev/null && sccache --show-stats 2>/dev/null || true; exit "$status"' EXIT
# The greeter is built twice: by the release build, and for the initramfs (boot_greeter, phase
# rust-boot-greeter), unless TILO_BOOT_GREETER=apart leaves that to `--boot`.
if [[ $TILO_COMPILER_CACHE == off ]]; then
  if [[ -n ${RUSTC_WRAPPER:-}${SCCACHE_BUCKET:-}${SCCACHE_ENDPOINT:-}${SCCACHE_DIR:-}${ACTIONS_CACHE_URL:-}${ACTIONS_RUNTIME_TOKEN:-}${AWS_ACCESS_KEY_ID:-} ]]; then
    echo 'a build without the compiler cache received compiler-cache settings' >&2; exit 1
  fi
  export RUSTC_WRAPPER=
  echo 'compiling without a compiler cache' >&2
elif [[ -n ${RUSTC_WRAPPER:-} ]]; then
  printf 'compiler cache: %s, as the build was given it\n' "$RUSTC_WRAPPER"
elif [[ $TILO_COMPILER_CACHE == local ]]; then
  export RUSTC_WRAPPER=sccache SCCACHE_DIR=${SCCACHE_DIR:-$src/target/.sccache} SCCACHE_IGNORE_SERVER_IO_ERROR=1
  export SCCACHE_SERVER_UDS=$scratch/tilo-os-sccache.sock
  if ! sccache --start-server; then
    [[ $TILO_REQUIRE_COMPILER_CACHE != 1 ]] || { echo 'the required compiler cache did not start' >&2; exit 1; }
    export RUSTC_WRAPPER=
    echo 'sccache did not start; compiling without it' >&2
  fi
else
  echo 'compiling without a compiler cache' >&2
fi

python3 -I crates/os/ntfs-mount/native/build.py --out "$out/ntfs-mount/fuse-handoff.so"

build_phase app-plan
rm -f "$out/app-collection" "$out/app-plan.json"
if [[ ${TILO_APP_SOURCES:-} == apart ]]; then
  # The image collection needs the tilolang compiler and process. Let
  # --apps read the packages. Only sources Rust embeds need a relink.
  [[ $TILO_PREBUILT_APPS == 0 && $TILO_APP_COLLECTION == image ]] \
    || { echo 'Only the source-built image collection can stage apps separately' >&2; exit 1; }
  printf '%s\n' "$TILO_APP_COLLECTION" > "$out/app-collection"
  build_tilolang=1
else
  plan_apps "$TILO_APP_COLLECTION" "$out"
  build_tilolang=$(python3 -I -c 'import json,sys; print(int(bool(json.load(open(sys.argv[1])).get("tilolang"))))' "$out/app-plan.json")
fi

# Cargo locks the release and thin-app profiles separately. Overlapping
# them shortened the ARM64 cold compile, with no gain on x86-64. Local
# LTO builds size their job count for one linker at a time.
parallel_thin=0
if [[ $TILO_RUST_LTO == off ]] ||
   [[ $cold == 1 && ${TILO_BOOT_GREETER:-} == apart && $(uname -m) == aarch64 ]]; then
  parallel_thin=1
fi

case "$TILO_RUST_LTO" in \
         thin|off) ;; \
         *) printf '%s\n' 'TILO_RUST_LTO must be thin or off' >&2; exit 1 ;; \
       esac \
    && built_sources="$target/.tilo-built-sources-apps${TILO_PREBUILT_APPS}-desktop${TILO_PREBUILT_DESKTOP}-browser${TILO_WITH_BROWSER}" \
    && case "$TILO_CARGO_FRESHNESS" in \
         cargo) ;; \
         clean) cargo clean --release && cargo clean --profile thin-app ;; \
         content) sh os/scripts/cargo-freshness.sh "$src" "$built_sources" \
                    || { cargo clean --release && cargo clean --profile thin-app; } ;; \
         *) printf '%s\n' 'TILO_CARGO_FRESHNESS must be cargo, clean or content' >&2; exit 1 ;; \
       esac \
    && if [ "${TILO_WITH_BROWSER}" = "0" ]; then THIN_EXCLUDES="browser"; else THIN_EXCLUDES=""; fi \
    && if [ "${TILO_PREBUILT_DESKTOP}" = 1 ]; then \
         DESKTOP_RELEASE_ARGS=""; \
       else \
         DESKTOP_RELEASE_ARGS="-p tilo-session --bin tilo-session -p tilo-daemon --bin tilo-runtime -p launcher --bin tilo-launcher -p tilo-unlock-helper --bin tilo-unlock-helper"; \
       fi \
    && if [ "$build_tilolang" = 1 ]; then \
         TILOLANG_RELEASE_ARGS="-p tilolang-cli -p tilolang"; \
         TILOLANG_RELEASE_BINS="--bin tilolang --bin tilolang-std"; \
       else \
         TILOLANG_RELEASE_ARGS=""; \
         TILOLANG_RELEASE_BINS=""; \
       fi \
    && RELEASE_ARGS="${DESKTOP_RELEASE_ARGS} -p tilo-fs -p tilo-device-steps -p greeter -p imager -p tilo-runtime-bundle -p tilo-rollback -p tilo-auth -p tilo-boot-signin -p tilo-esp-write -p tilo-extension -p tilo-staging-reclaim -p tilo-install-helpers -p tilo-boot-order -p tilo-image-policy-check -p tilo-board-successor -p tilo-firstboot-files -p tilo-crypto -p tilo-user-identity -p tilo-device-identity -p tilo-cli -p package-actions -p app-cli -p ush -p tilo-projector-broker -p tilo-flight-log -p tilo-pdf -p tilo-app-package-cli -p tilo-control -p cli-shim -p local-model-service -p tilo-model-gateway -p tilo-secret-service -p compat-service -p account-credentials -p linux-vm -p tilo-ntfs-mount -p tilo-device-vpn -p tilo-net-answers -p tilo-app-keeper -p tilo-audio-service -p tilo-messaging-service -p tilolang-process ${TILOLANG_RELEASE_ARGS}" \
    && RELEASE_BINS="--bin fs --bin tilo-device-step --bin tilo-model-manager --bin tilo-speech-worker --bin tilo-model-gateway --bin tilo-secret-service --bin tilo-greeter --bin tilo-installer --bin tilo-firstboot-home-seeds --bin tilo-runtime-bundle --bin tilo-rollback --bin tilo-authd --bin tilo-auth --bin tilo-boot-signin --bin tilo-esp-write --bin tilo-extension --bin tilo-staging-reclaim --bin tilo-install-handoff-copy --bin tilo-install-dev-ssh --bin tilo-installer-offline-target --bin tilo-staging-handoff --bin tilo-vm-install-proof --bin tilo-boot-order --bin tilo-default-start --bin tilo-image-policy-check --bin tilo-board-successor --bin tilo-firstboot-files --bin tilo-crypto --bin tilo-image-trust --bin tilo-device-key-init --bin tilo --bin app --bin tilo-app-package --bin tilo-control --bin tilo-cli-shim --bin tilo-ush --bin tilo-projector --bin tilo-flight-recorder --bin tilo-session-report --bin tilo-pdf-helper --bin tilo-system-extension-manager --bin tilo-windows-runtime --bin tilo-linux-vm --bin tilo-account-credential --bin tilo-ntfs-mount --bin tilo-device-vpn --bin tilo-net-answers --bin tilo-app-keeper --bin tilo-audio --bin tilo-messaging --bin tilolang-process ${TILOLANG_RELEASE_BINS}" \
    && if [ "$build_tilolang" = 1 ]; then THIN_RUNTIMES=tilolang-process; else THIN_RUNTIMES=""; fi \
    && build_thin_apps() { \
         EXCLUDE_PACKAGES="${THIN_EXCLUDES}" \
         WITH_RUNTIMES="${THIN_RUNTIMES}" \
         CARGO_PROFILE_THIN_APP_CODEGEN_UNITS="$([ "$TILO_RUST_LTO" = off ] && echo 16 || echo 1)" \
         EXTRA_CARGO_ARGS="$1" \
           os/scripts/build-thin-apps.sh; \
       } \
    && thin_pid="" \
    && if [ "${TILO_PREBUILT_APPS}" != 1 ] && [ "$parallel_thin" = 1 ]; then \
         { ( thin_started=$(date +%s); build_thin_apps "" \
             && printf 'TILO_BUILD_TIMING phase=rust-thin-apps-parallel elapsed_seconds=%s exit_code=0\n' "$(( $(date +%s) - thin_started ))" \
           ) > "$scratch/tilo-thin-apps.log" 2>&1 & } \
         && thin_pid=$!; \
       fi \
    && build_phase rust-release \
    && release_units="$([ "$TILO_RUST_LTO" = off ] && echo 16 || echo 8)" \
    && CARGO_PROFILE_RELEASE_LTO="$TILO_RUST_LTO" \
       CARGO_PROFILE_RELEASE_CODEGEN_UNITS="$release_units" \
       CARGO_PROFILE_RELEASE_DEBUG="$TILO_RUST_DEBUGINFO" \
       cargo build --release "${release_config[@]}" ${TILO_CARGO_TIMINGS:+--timings} ${RELEASE_ARGS} ${RELEASE_BINS} --features tilo-model-gateway/local-models,tilo-model-gateway/host-backend,imager/installation,imager/destination \
    && { [ -z "$TILO_CARGO_TIMINGS" ] || python3 -I os/scripts/cargo-timings-summary.py $target/cargo-timings/cargo-timing.html; } \
    && build_phase rust-windows-vm \
    && CARGO_PROFILE_RELEASE_LTO="$TILO_RUST_LTO" \
       CARGO_PROFILE_RELEASE_CODEGEN_UNITS="$release_units" \
       CARGO_PROFILE_RELEASE_DEBUG="$TILO_RUST_DEBUGINFO" \
       cargo build --release -p windows-vm \
         --bin tilo-windows-vm-control --bin tilo-windows-rail \
    && build_phase rust-pam \
    && CARGO_PROFILE_RELEASE_LTO="$TILO_RUST_LTO" \
       CARGO_PROFILE_RELEASE_CODEGEN_UNITS="$release_units" \
       CARGO_PROFILE_RELEASE_DEBUG="$TILO_RUST_DEBUGINFO" \
       cargo build --release -p pam-tilo --lib \
    && build_phase rust-output-validation \
    && missing=0 \
    && for b in tilo-session tilo-runtime tilo-device-step tilo-projector tilo-flight-recorder tilo-session-report tilo-pdf-helper fs tilo-linux-vm tilo-model-manager tilo-speech-worker tilo-model-gateway tilo-secret-service tilo-greeter tilo-installer tilo-firstboot-home-seeds tilo-runtime-bundle tilo-launcher tilo-unlock-helper tilo-rollback tilo-authd tilo-auth tilo-boot-signin tilo-esp-write tilo-extension tilo-staging-reclaim tilo-install-handoff-copy tilo-install-dev-ssh tilo-installer-offline-target tilo-staging-handoff tilo-vm-install-proof tilo-boot-order tilo-default-start tilo-image-policy-check tilo-board-successor tilo-firstboot-files tilo-crypto tilo-image-trust tilo-device-key-init tilo app tilo-app-package tilo-control tilo-cli-shim tilo-ush tilo-system-extension-manager tilo-windows-vm-control tilo-windows-rail tilo-windows-runtime tilo-account-credential tilo-ntfs-mount tilo-device-vpn tilo-net-answers tilo-app-keeper tilo-audio tilo-messaging tilolang-process; do \
         case "${TILO_PREBUILT_DESKTOP}:$b" in 1:tilo-session|1:tilo-launcher|1:tilo-unlock-helper|1:tilo-runtime) continue ;; esac; \
         if [ ! -x "$target/release/$b" ]; then \
           printf 'Required build output is missing: %s\n' "$b" >&2; missing=1; \
         fi; \
       done \
    && if [ ! -f "$target/release/libpam_tilo.so" ]; then \
         printf 'Required build output is missing: %s\n' libpam_tilo.so >&2; missing=1; \
       fi \
    && if [ -n "$TILOLANG_RELEASE_BINS" ]; then \
         for b in tilolang tilolang-std; do \
           [ -x "$target/release/$b" ] || { printf 'Required build output is missing: %s\n' "$b" >&2; missing=1; }; \
         done; \
       fi \
    && [ "$missing" = 0 ] \
    && build_phase rust-stage-outputs \
    && mkdir -p "$out" "$out"/thin-apps \
    && if [ "${TILO_PREBUILT_DESKTOP}" = 1 ]; then \
         cp os/desktop-artifacts/tilo-session \
            os/desktop-artifacts/tilo-runtime \
            os/desktop-artifacts/tilo-launcher \
            os/desktop-artifacts/tilo-unlock-helper \
            "$out"/; \
       else \
         cp $target/release/tilo-session \
            $target/release/tilo-runtime \
            $target/release/tilo-launcher \
            $target/release/tilo-unlock-helper \
            "$out"/; \
       fi \
    && cp $target/release/tilo-projector \
          $target/release/tilo-flight-recorder \
          $target/release/tilo-session-report \
          $target/release/tilo-pdf-helper \
          $target/release/fs \
          $target/release/tilo-device-step \
          $target/release/tilo-linux-vm \
          $target/release/tilo-model-manager \
          $target/release/tilo-speech-worker \
          $target/release/tilo-model-gateway \
          $target/release/tilo-secret-service \
          $target/release/tilo-system-extension-manager \
          $target/release/tilo-greeter \
          $target/release/tilo-installer \
          $target/release/tilo-firstboot-home-seeds \
          $target/release/tilo-runtime-bundle \
          $target/release/tilo-rollback \
          $target/release/tilo-authd \
          $target/release/tilo-auth \
          $target/release/libpam_tilo.so \
          $target/release/tilo-boot-signin \
          $target/release/tilo-esp-write \
          $target/release/tilo-extension \
          $target/release/tilo-staging-reclaim \
          $target/release/tilo-install-handoff-copy \
          $target/release/tilo-install-dev-ssh \
          $target/release/tilo-installer-offline-target \
          $target/release/tilo-staging-handoff \
          $target/release/tilo-vm-install-proof \
          $target/release/tilo-boot-order \
          $target/release/tilo-default-start \
          $target/release/tilo-image-policy-check \
          $target/release/tilo-board-successor \
          $target/release/tilo-firstboot-files \
          $target/release/tilo-crypto \
          $target/release/tilo-image-trust \
          $target/release/tilo-device-key-init \
          $target/release/tilo \
          $target/release/app \
          $target/release/tilo-app-package \
          $target/release/tilo-control \
          $target/release/tilo-cli-shim \
          $target/release/tilo-ush \
          $target/release/tilo-windows-vm-control \
          $target/release/tilo-windows-rail \
          $target/release/tilo-windows-runtime \
          $target/release/tilo-account-credential \
          $target/release/tilo-ntfs-mount \
          $target/release/tilo-device-vpn \
          $target/release/tilo-net-answers \
          $target/release/tilo-app-keeper \
          $target/release/tilo-audio \
          $target/release/tilo-messaging \
          $target/release/tilolang-process \
          "$out"/ \
    && if [ -n "$TILOLANG_RELEASE_BINS" ]; then cp $target/release/tilolang $target/release/tilolang-std "$out"/; fi \
    && ln -sfn app "$out"/store \
    && ln -sfn tilo "$out"/system \
    && mkdir -p "$out"/completions/bash "$out"/completions/fish "$out"/completions/zsh \
    && $target/release/tilo completions bash > "$out"/completions/bash/tilo \
    && $target/release/app completions bash > "$out"/completions/bash/app \
    && $target/release/tilo completions fish > "$out"/completions/fish/tilo.fish \
    && $target/release/app completions fish > "$out"/completions/fish/app.fish \
    && $target/release/tilo completions zsh > "$out"/completions/zsh/_tilo \
    && $target/release/app completions zsh > "$out"/completions/zsh/_app \
    && build_phase rust-thin-apps \
    && if [ "${TILO_PREBUILT_APPS}" = 1 ]; then \
         mkdir -p "$out"/prebuilt-apps \
         && cp os/app-artifacts/*.tapp "$out"/prebuilt-apps/ \
         && mkdir -p "$out/prebuilt-runtime" && cp -a os/app-runtime/tilo-runtime "$out/prebuilt-runtime/" \
         && if [ -d os/app-runtime/tilolang ]; then cp -a os/app-runtime/tilolang "$out/prebuilt-runtime/"; fi \
         && cp os/app-runtime/runtime-bundle-publisher.hex "$out"/ \
         && RUNTIME_DYLIB="$(find "$out/prebuilt-runtime/tilo-runtime" -name libruntime_dylib.so -print -quit)" \
         && [ -n "$RUNTIME_DYLIB" ] \
         && cp "$RUNTIME_DYLIB" "$out"/libruntime_dylib.so \
         && find "$(dirname "$RUNTIME_DYLIB")" -maxdepth 1 -name 'libtilo_*_engine.so' -printf '%f\n' \
              | sort > "$out"/runtime-engines \
         && while IFS= read -r engine; do cp "$(dirname "$RUNTIME_DYLIB")/$engine" "$out"/; done < "$out"/runtime-engines; \
       else \
         if [ -n "$thin_pid" ]; then \
           thin_status=0; wait "$thin_pid" || thin_status=$?; \
           cat "$scratch/tilo-thin-apps.log"; \
           [ "$thin_status" = 0 ]; \
         else \
           build_thin_apps "${TILO_CARGO_TIMINGS:+--timings}" \
           && { [ -z "$TILO_CARGO_TIMINGS" ] || python3 -I os/scripts/cargo-timings-summary.py $target/cargo-timings/cargo-timing.html; }; \
         fi \
         && for m in apps/*/tilo-app.toml; do \
              [ -e "$m" ] || continue; \
              p="$(sed -n 's/^name *= *"\([^"]*\)".*/\1/p' "$(dirname "$m")/Cargo.toml" | head -1)"; \
              b="$(basename "$(sed -n 's/^bin  *= *"\([^"]*\)".*/\1/p' "$m" | head -1)")"; \
              case " ${THIN_EXCLUDES} " in *" $p "*) continue ;; esac; \
              [ -z "$b" ] || cp "$target/thin-app/$b" "$out"/thin-apps/; \
            done \
         && cp $target/thin-app/libruntime_dylib.so "$out"/ \
         && cp $target/thin-app/runtime-engines "$out"/runtime-engines \
         && while IFS= read -r engine; do cp "$target/thin-app/$engine" "$out"/; done < "$out"/runtime-engines \
         && if [ -n "$THIN_RUNTIMES" ]; then cp "$target/thin-app/tilolang-process" "$out"/thin-apps/; fi \
         && LIBSTD="$(find "$(rustc --print target-libdir)" -maxdepth 1 -name 'libstd-*.so' -print -quit)" \
         && [ -n "${LIBSTD}" ] \
         && cp "${LIBSTD}" "$out"/; \
       fi \
    && build_phase rust-boot-greeter \
    && if [ "${TILO_BOOT_GREETER:-}" != apart ]; then boot_greeter "$out"; fi \
    && build_phase chromium-engine \
    && if [ "${TILO_WITH_BROWSER}" = 0 ] || [ "${TILO_CHROMIUM_ENGINE:-}" = apart ]; then \
         :; \
       elif [ -n "${TILO_CHROMIUM_ENGINE:-}" ]; then \
         cp -a "$TILO_CHROMIUM_ENGINE"/chromium-engine "$out"/ \
         && test -x "$out"/chromium-engine/chromium/tilo-chromium-host; \
       else \
         chromium_engine "$out" "$target" "$assets"; \
       fi \
    && if [ "$TILO_CARGO_FRESHNESS" = content ]; then \
         sh os/scripts/cargo-freshness.sh --built "$built_sources"; \
       fi \
    && build_phase rust-cleanup \
    && if [ "$TILO_CARGO_FRESHNESS" = clean ]; then \
         find "$target" -mindepth 1 -maxdepth 1 -exec rm -rf -- {} +; \
       fi \
    || exit
# errexit ignores a failure anywhere in the list above but in its last command,
# so `|| exit` is what stops the build at a phase that fails.

build_phase app-sources
rm -rf "$out/apps" "$out/language-packs" "$out/fonts"
if [[ ! -f $out/app-collection ]]; then
  stage_app_sources "$out"
fi
if [[ $TILO_PREBUILT_APPS != 1 ]]; then
  python3 -I tools/font-catalog.py prepare crates/ui/ui-core/assets/fonts "$out/fonts" --scope product
fi

# Every shipped program's symbol table keeps its functions, which a crash log names frames
# from, and loses the local data and label symbols no frame is in: a fifth of the programs' bytes.
build_phase symbols
os/scripts/trim-symbols.sh "$out" \
    && { [ "${TILO_PREBUILT_APPS}" = 1 ] || [ ! -d "$out"/thin-apps ] \
         || os/scripts/trim-symbols.sh "$out"/thin-apps; } \
    || exit

build_phase elf-hardening
os/scripts/verify-elf-hardening.sh "$out" \
    && { [ "${TILO_PREBUILT_APPS}" = 1 ] \
         || os/scripts/verify-elf-hardening.sh "$out"/thin-apps; } \
    && os/scripts/verify-elf-hardening.sh "$out"/libruntime_dylib.so \
         $(sed "s|^|$out/|" "$out/runtime-engines") \
    || exit

# Every file's digest, which the stage that installs the tree's programs copies before it
# bind-mounts the tree (os/image/helpers/component-files.Containerfile): buildah keys that step by
# its instruction and the layer below, not by what it mounts, so a kept build would install an
# earlier tree without it.
build_phase digests
(cd "$out" && find . -type f ! -name sha256sums -print0 | LC_ALL=C sort -z | xargs -0 sha256sum) > "$scratch/sha256sums"
mv "$scratch/sha256sums" "$out/sha256sums"
