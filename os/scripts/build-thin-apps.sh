#!/usr/bin/env bash
# Resolve tapp applications and the shared Rust/UI runtime in one Cargo
# graph. One graph is a correctness requirement: Rust dylib symbols include
# crate hashes, and independently resolving apps can otherwise produce thin
# binaries that expect different builds of libruntime_dylib.so.
set -euo pipefail

REPO="${REPO:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)}"
EXCLUDE_PACKAGES=" ${EXCLUDE_PACKAGES:-} "
INCLUDE_PACKAGES=" ${INCLUDE_PACKAGES:-} "
BUILD_PACKAGES=" ${BUILD_PACKAGES:-} "
# Runtime bundles' binaries (crates/lang/*/tilo-runtime.toml, by package) that join the graph beside
# every app, as an app does: the image's packing bakes the tilolang runtime from the graph
# whose libruntime_dylib.so it ships, so it is built in that one build, not a second.
WITH_RUNTIMES=" ${WITH_RUNTIMES:-} "
# BUILD_RUNTIME_ONLY=1 builds the shared runtime, its engines and the account probe in the
# collection's graph and no app binary: what every app's thin build has in common. Apps built later in the same build directory, with
# the same packages and features, find these units fresh.
BUILD_RUNTIME_ONLY="${BUILD_RUNTIME_ONLY:-}"
case "$BUILD_RUNTIME_ONLY" in ""|1) ;; *) echo "BUILD_RUNTIME_ONLY must be 1 or unset" >&2; exit 1 ;; esac
if [ "$BUILD_RUNTIME_ONLY" = 1 ] && [ "$BUILD_PACKAGES" != "  " ]; then
    echo "BUILD_RUNTIME_ONLY builds no app: it takes no BUILD_PACKAGES" >&2
    exit 1
fi
# Package features a build turns on (`package/feature`, comma-separated): a
# screenshot capture's `samples`, never a release's.
APP_FEATURES="${APP_FEATURES:-}"
PROFILE="${PROFILE:-thin-app}"
# The thin-dev profile is a developer session's build, never published: it
# compiles for build speed, so the app crates keep the profile's settings
# rather than being optimised for size in one unit (here and in
# rustc-thin-app-wrapper.sh). Every other profile builds apps as they ship.
optimize=size
[ "$PROFILE" = thin-dev ] && optimize=speed
BUILD_PHASE="${BUILD_PHASE:-all}"
case "$BUILD_PHASE" in all|build|verify) ;; *) echo "invalid thin build phase" >&2; exit 1 ;; esac
TARGET_DIR="${TARGET_DIR:-${CARGO_TARGET_DIR:-$REPO/target}}"
# The caller's Cargo configuration. Cargo selects a compiler from configuration and probes it while
# it resolves the graph, so the metadata scans below take the `--config` arguments too; a compiler
# named only on the build line would be bypassed by them. Only `--config` travels there: the
# caller's other arguments may be build-only (`--timings`), which `cargo metadata` refuses.
read -r -a extra_cargo_args <<< "${EXTRA_CARGO_ARGS:-}"
metadata_cargo_args=()
index=0
while [ "$index" -lt "${#extra_cargo_args[@]}" ]; do
    if [ "${extra_cargo_args[$index]}" = --config ]; then
        metadata_cargo_args+=(--config "${extra_cargo_args[$((index + 1))]:-}")
        index=$((index + 1))
    fi
    index=$((index + 1))
done
THIN_APP_WRAPPER=/proc/self/cwd/tools/ci/rustc-thin-app-wrapper.sh
# The dylib's linker is runtime-dylib-lazy-link.py, and what it generates is the runtime's lazy
# loader: a change to it must relink the runtime, and Cargo does not fingerprint a linker the
# wrapper hands rustc. The wrapper is given a copy named by the script's content instead, so a
# changed loader gives the runtime's link different arguments and none of the kept build's or the
# compiler cache's answer for the old one is served (checked after the build, below).
lazy_link_sha=$(sha256sum "$REPO/tools/ci/runtime-dylib-lazy-link.py" | cut -c1-16)
lazy_link_dir="$TARGET_DIR/lazy-link/$lazy_link_sha"
mkdir -p "$lazy_link_dir"
install -m 0755 "$REPO/tools/ci/runtime-dylib-lazy-link.py" "$lazy_link_dir/runtime-dylib-lazy-link.py"
export TILO_LAZY_LINK_SCRIPT="$lazy_link_dir/runtime-dylib-lazy-link.py"
# Whether this runs in a t job, which gives every compile its own wrapper and the compiler cache
# (RUSTC_WRAPPER, with T_CACHE_SOCKET). The job's cargo is plain cargo behind that wrapper, and
# takes the size wrapper below as configuration; `t cargo`'s own front end refuses it before any
# job starts.
t_job=0
if [[ ${RUSTC_WRAPPER:-} == /run/t/wrapper && -n ${T_CACHE_SOCKET:-} ]]; then
    t_job=1
fi
# The size wrapper is Cargo configuration on the command line. A front end that forwards to
# `t cargo` refuses it (build.rustc-wrapper and build.rustc-workspace-wrapper) as a usage error:
# t runs every compile of a job through its own wrapper and resolves the build's unit graph from
# the workspace's manifests alone, where no program of the checkout is. Only the build at the end
# of this script would say so, after every metadata scan and after whatever the caller built
# before it, so ask the front end first — once the request itself is known to name packages in the
# graph (below), and before anything is built. Ask with cargo's help, which builds nothing: a t
# job takes the settings, a front end that forwards to `t cargo` does not. The help runs in a
# directory of its own below the build directory, so a front end that acts on its working
# directory leaves the build's tree alone, and one that reads the project still finds it. It gets
# a compiler home of its own as well: asking for help must not cache a compiler probe under the
# caller's home, where the build would then replay it instead of running the compiler it chose.
front_end_refusal() {
    local probe_dir probe_home refusal rc
    probe_dir=$(mktemp -d "$TARGET_DIR/.thin-app-probe.XXXXXX") || return 1
    probe_home=$(mktemp -d "$TARGET_DIR/.thin-app-probe-home.XXXXXX") || { rm -rf "$probe_dir"; return 1; }
    if refusal=$(cd "$probe_dir" && CARGO_HOME="$probe_home" "${CARGO:-cargo}" build --help \
            --config 'build.rustc-workspace-wrapper=""' 2>&1 >/dev/null); then
        rc=0
    else
        rc=$?
    fi
    rm -rf "$probe_dir" "$probe_home"
    [ "$rc" -eq 0 ] && return 0
    echo "build-thin-apps: the cargo front end (${CARGO:-cargo}) refuses the compiler wrapper this build sets:" >&2
    printf '%s\n' "$refusal" | sed 's/^/  /' >&2
    echo 'run the thin build as a t job, where its compiles run through t'"'"'s own wrapper ("t test tilolang-runtime" builds the runtime; the local stack'"'"'s TILO_SH_BUILD=t takes its apps from the checks), not through a front end that forwards to `t cargo`' >&2
    return 1
}

# TILO_THIN_KEEP_SYMBOLS=1 keeps the symbol tables of the apps, the runtime and its engines, for
# reading what makes an app large (the app-binaries check); every package is built the same way
# otherwise. Shipped packages are stripped.
strip=symbols
[ "${TILO_THIN_KEEP_SYMBOLS:-}" = 1 ] && strip=none
packages=()
features=()
binary_crates=()
binaries=()
build_targets=()
selected_crates=()
app_profiles=()
app_packages=()
# A runtime bundle's binary (crates/lang/*/tilo-runtime.toml: the tilolang runtime,
# which every tilolang app's entrypoint executes) joins the graph only when
# BUILD_PACKAGES or WITH_RUNTIMES names it (the nested session, `tilolang dev`,
# an image that ships tilolang packages).
for manifest in "$REPO"/apps/*/tilo-app.toml "$REPO"/crates/lang/*/tilo-runtime.toml; do
    [ -f "$manifest" ] || continue
    dir="$(dirname "$manifest")"
    package="$(sed -n 's/^name *= *"\([^"]*\)".*/\1/p' "$dir/Cargo.toml" | head -1)"
    binary="$(sed -n 's/^bin  *= *"bin\/\([^"]*\)".*/\1/p' "$manifest" | head -1)"
    [ -n "$package" ] && [ -n "$binary" ] \
        || { echo "could not read package/binary from $dir" >&2; exit 1; }
    case "$EXCLUDE_PACKAGES" in
        *" $package "*) continue ;;
    esac
    if [ "${manifest##*/}" = tilo-runtime.toml ] && [[ "$BUILD_PACKAGES" != *" $package "* ]] \
        && [[ "$WITH_RUNTIMES" != *" $package "* ]]; then
        continue
    fi
    if [ "$INCLUDE_PACKAGES" != "  " ] && [ "${manifest##*/}" = tilo-app.toml ]; then
        case "$INCLUDE_PACKAGES" in
            *" $package "*) ;;
            *) continue ;;
        esac
    fi
    packages+=("-p" "$package")
    # Package overrides reach both the executable and app-owned libraries.
    # They are visible to Cargo and compiler caches before the wrapper runs;
    # matching only the binary crate name misses differently named libraries.
    # An app's own library beside it (apps/diffmerge -> apps/diffmerge-model, the
    # resource its package also carries as a model module) is app code that only
    # the tapp links, so it is compiled as the app is: the size profile here,
    # and the wrapper's size flags through TILO_THIN_BIN_CRATES. Left at the
    # profile's speed setting, the models made the apps 110 to 190 KB larger than
    # the same code had been inside the app. Another app beside it is a package
    # of its own here.
    owned=("$package")
    [ "${manifest##*/}" = tilo-app.toml ] && app_packages+=("$package")
    for sibling in $(sed -n 's/^[^#]*path *= *"\.\.\/\([^/"]*\)".*/\1/p' "$dir/Cargo.toml" | sort -u); do
        manifest_of=$REPO/apps/$sibling/Cargo.toml
        [ -f "$manifest_of" ] || continue
        [ -f "$REPO/apps/$sibling/tilo-app.toml" ] && continue
        library=$(sed -n 's/^name *= *"\([^"]*\)".*/\1/p' "$manifest_of" | head -1)
        owned+=("$library")
        lib_name=$(sed -n '/^\[lib\]/,/^\[/s/^name *= *"\([^"]*\)".*/\1/p' "$manifest_of" | head -1)
        binary_crates+=("${lib_name:-${library//-/_}}")
    done
    if [ "$optimize" = size ]; then
        for owned_package in "${owned[@]}"; do
            app_profiles+=(--config "profile.$PROFILE.package.\"$owned_package\".opt-level=\"z\""
                           --config "profile.$PROFILE.package.\"$owned_package\".codegen-units=1"
                           --config "profile.$PROFILE.package.\"$owned_package\".strip=\"$strip\"")
        done
    fi
    features+=("$package/thin")
    binary_crates+=("${binary//-/_}")
    if [ "$BUILD_RUNTIME_ONLY" != 1 ] && { [ "$BUILD_PACKAGES" = "  " ] || [[ "$BUILD_PACKAGES" == *" $package "* ]]; }; then
        binaries+=("$binary")
        selected_crates+=("${binary//-/_}")
        build_targets+=(--bin "$binary")
    fi
done

[ "${#packages[@]}" -gt 0 ] || { echo "no tapp applications selected" >&2; exit 1; }

# Runtime engines (crates/engines/loadable/*): Rust dylibs chained on
# the runtime, each mapped only by the app that uses it, and shipped beside
# libruntime_dylib.so in the runtime bundle. The bundle must not depend on
# which apps this run selects, so every engine is built every time, through
# its `<package>-check` binary: Cargo builds a library only for a target that
# needs it, and `--lib` would build every app's library too.
engines=()
for manifest in "$REPO"/crates/engines/loadable/*/Cargo.toml; do
    [ -f "$manifest" ] || continue
    engine="$(sed -n 's/^name *= *"\([^"]*\)".*/\1/p' "$manifest" | head -1)"
    [ -n "$engine" ] || { echo "could not read the package name of $manifest" >&2; exit 1; }
    grep -Fq "name = \"$engine-check\"" "$manifest" \
        || { echo "runtime engine $engine has no $engine-check binary" >&2; exit 1; }
    engines+=("$engine")
    packages+=("-p" "$engine")
    features+=("$engine/thin")
    binary_crates+=("${engine//-/_}_check")
    build_targets+=(--bin "$engine-check")
done
# A library only apps link, outside the runtime and its engines (the terminal
# emulator, the QR decoder, the virtual-machine client, a model crate another
# app's model builds on), is app code that one tapp or a few carry, so it is
# compiled as the apps are: the size profile, and the wrapper's size flags for
# a workspace crate. Left at the profile's speed setting, every app paid for
# such a library at speed size: Windows 77 KB of the VM client's code, Chat
# 121 KB of its view and moderation crates, TOTP 163 KB of its QR decoder.
# A crate the runtime or an engine also links keeps the runtime's setting,
# whatever version: a second setting would build it twice and change the
# runtime. The set reads every app in the graph, not the selected ones, so a
# tapp's bytes do not depend on which apps a run builds. The graph is resolved
# with the build's own features: an engine's crates are optional behind its
# `thin` feature, and without it the contact directory and the resource model
# looked like app-only libraries, were built for size, and the engine that
# links them exported every generic instance shared generics made of them.
if [ "$optimize" = size ]; then
    app_only=$(cd "$REPO" && "${CARGO:-cargo}" metadata --format-version 1 --offline --locked \
        --features "$(IFS=,; echo "${features[*]}")" \
        ${metadata_cargo_args[@]+"${metadata_cargo_args[@]}"} \
        | APPS="${app_packages[*]}" ENGINES="${engines[*]}" python3 -c '
import json, os, sys
meta = json.load(sys.stdin)
packages = {p["id"]: p for p in meta["packages"]}
deps = {n["id"]: [d["pkg"] for d in n["deps"]
                  if any(k["kind"] is None for k in d["dep_kinds"])]
        for n in meta["resolve"]["nodes"]}
by_name = {}
for pid, package in packages.items():
    by_name.setdefault(package["name"], []).append(pid)
def closure(names):
    seen, todo = set(), [pid for name in names for pid in by_name.get(name, [])]
    while todo:
        pid = todo.pop()
        if pid in seen:
            continue
        seen.add(pid)
        todo.extend(deps.get(pid, ()))
    return {packages[pid]["name"] for pid in seen}
apps = os.environ["APPS"].split()
shared = closure(["runtime-dylib", *os.environ["ENGINES"].split()])
members = set(meta["workspace_members"])
for name in sorted(closure(apps) - shared - set(apps)):
    pids = by_name[name]
    targets = [t for pid in pids for t in packages[pid]["targets"]]
    if any("proc-macro" in t["kind"] for t in targets):
        continue
    lib = next((t["name"] for t in targets if "lib" in t["kind"] or "rlib" in t["kind"]), None)
    member = lib is not None and any(pid in members for pid in pids)
    print(name, lib.replace("-", "_") if member else "-")')
    while read -r library crate; do
        [ -n "$library" ] || continue
        [[ " ${app_profiles[*]} " == *"package.\"$library\".opt-level"* ]] && continue
        app_profiles+=(--config "profile.$PROFILE.package.\"$library\".opt-level=\"z\""
                       --config "profile.$PROFILE.package.\"$library\".codegen-units=1")
        [ "$crate" = - ] || binary_crates+=("$crate")
    done <<<"$app_only"
fi
# An engine no workspace crate depends on (the ad-block compiler, which the
# toolkit opens with dlopen) is reached only through its unmangled entry
# points: the wrapper links it exporting only those, so the code they do not
# reach goes too.
entry_engines=$(cd "$REPO" && "${CARGO:-cargo}" metadata --no-deps --format-version 1 --offline --locked \
    ${metadata_cargo_args[@]+"${metadata_cargo_args[@]}"} \
    | python3 -c '
import json, sys
packages = json.load(sys.stdin)["packages"]
engines = {p["name"] for p in packages if "/crates/engines/loadable/" in p["manifest_path"].replace("\\", "/")}
named = {d["name"] for p in packages for d in p["dependencies"] if p["name"] != d["name"]}
print(":".join(sorted(e.replace("-", "_") for e in engines - named)))')
[ "${#binaries[@]}" -gt 0 ] || [ "$BUILD_RUNTIME_ONLY" = 1 ] || { echo "no tapp binaries selected" >&2; exit 1; }
for requested in $BUILD_PACKAGES; do
    [[ " ${packages[*]} " = *" -p $requested "* ]] || {
        echo "requested app is outside the runtime graph: $requested" >&2; exit 1;
    }
done
# The request names packages in the graph, so a build will follow: make the build directory and
# settle the front end's refusal before anything else is written or built. An unknown package
# fails above, before a target directory exists.
if [ "$t_job" -eq 0 ] && [ "$BUILD_PHASE" != verify ]; then
    mkdir -p "$TARGET_DIR"
    front_end_refusal || exit 1
fi
feature_csv="$(IFS=,; echo "${features[*]}")"
# The features name apps by package. An app this run leaves out
# (EXCLUDE_PACKAGES, or outside INCLUDE_PACKAGES: the image without Browser)
# is not selected, and Cargo refuses the whole build for a feature of a
# package it does not select, so its features are left out with it.
IFS=, read -r -a app_feature_pairs <<< "$APP_FEATURES"
for pair in ${app_feature_pairs[@]+"${app_feature_pairs[@]}"}; do
    case " ${packages[*]} " in
        *" -p ${pair%%/*} "*) feature_csv="$feature_csv,$pair" ;;
    esac
done
thin_crates="$(IFS=:; echo "${binary_crates[*]}")"

# Keep every package and feature in resolution, but select only requested binary
# targets. Cargo still builds their runtime dependency and gives it the same
# unified dependency features as a full collection build.
#
# Release jobs raise CARGO_PROFILE_RELEASE_* for faster fat links. thin-app
# inherits release, so those overrides would otherwise change every dependency
# compiled into the thin graph (and the wrapper can only reset the final tapp
# crate). Drop them for this invocation so image and CI thin apps share one
# size-oriented profile.
unset CARGO_PROFILE_RELEASE_CODEGEN_UNITS CARGO_PROFILE_RELEASE_LTO \
      CARGO_PROFILE_RELEASE_OPT_LEVEL CARGO_PROFILE_RELEASE_PANIC \
      CARGO_PROFILE_RELEASE_STRIP CARGO_PROFILE_RELEASE_DEBUG
#
# The size wrapper and the crates it applies to are Cargo configuration on the
# command line rather than environment, so they reach rustc through any Cargo
# front end, including one that builds on another machine and forwards only
# its own allowlist of variables.
cd "$REPO"
# A compiler cache must see the real compiler after the workspace wrapper adds
# its flags. Cargo runs RUSTC_WRAPPER first and hands it the workspace wrapper
# as the compiler, so a cache there keys a workspace crate by the arguments
# before the size flags: it served a crate compiled with the old flags after
# the wrapper changed them (t's rustc-wrapper caches library crates so). Every
# outer wrapper moves behind the workspace wrapper; sccache keeps its basename
# (thin-app/sccache) so cc-rs uses the same native compiler cache, any other
# goes through thin-app/rustc-wrapper. Outside this order, sccache 0.17 rejects
# an absolute compiler as a second input.
#
# A t job gives every compile its own wrapper and the compiler cache, and cargo
# hands that wrapper the workspace wrapper as the compiler: in front, t would
# have to key the arguments before the wrapper adds its flags, and it caches no
# compile of a workspace wrapper that isn't clippy's, so every member compiled
# again on every dispatch. In the workspace wrapper's place, t is the compiler
# the wrapper runs, and every flag the wrapper adds is in the arguments it keys.
under_t=$t_job
wrapper_config=(--config "build.rustc-workspace-wrapper=\"$THIN_APP_WRAPPER\"")
if [ "$under_t" -eq 0 ] && [[ -n ${RUSTC_WRAPPER:-} && ${RUSTC_WRAPPER} != "$REPO"/tools/ci/thin-app/* ]]; then
    cache_path=$RUSTC_WRAPPER
    cache_config=$(python3 -c 'import json, sys; print(json.dumps(sys.argv[1]))' "$cache_path")
    export TILO_THIN_SCCACHE="$cache_path"
    if [[ $cache_path == */sccache || $cache_path == sccache ]]; then
        export RUSTC_WRAPPER="$REPO/tools/ci/thin-app/sccache"
    else
        export RUSTC_WRAPPER="$REPO/tools/ci/thin-app/rustc-wrapper"
    fi
    extra_cargo_args+=(--config "build.rustc-wrapper=\"$RUSTC_WRAPPER\""
                      --config "env.TILO_THIN_SCCACHE.value=$cache_config"
                      --config "env.TILO_THIN_SCCACHE.force=true")
elif [ "$under_t" -eq 0 ] && [[ ${RUSTC_WRAPPER-unset} != "$REPO"/tools/ci/thin-app/* ]]; then
    # The dispatcher runs every compile, also with no cache: it maps the tree's and the
    # build directory's paths. An empty RUSTC_WRAPPER asks for no cache (and would keep
    # cargo from running the dispatcher). A front end that runs cargo on another machine
    # may give it a cache this script cannot see: as configuration
    # (CARGO_BUILD_RUSTC_WRAPPER) the setting here replaces it and the dispatcher runs it
    # behind the workspace wrapper; as RUSTC_WRAPPER it would run in front of it, where it
    # cannot start the workspace wrapper (THIN_APP_WRAPPER names it from the compiler's
    # working directory, which a cache server does not share).
    if [[ ${RUSTC_WRAPPER+set} ]]; then
        unset RUSTC_WRAPPER
        extra_cargo_args+=(--config 'env.TILO_THIN_SCCACHE.value=""'
                          --config 'env.TILO_THIN_SCCACHE.force=true')
    fi
    extra_cargo_args+=(--config 'build.rustc-wrapper="tools/ci/thin-app/sccache"')
elif [ "$under_t" -eq 1 ]; then
    # The workspace wrapper is named where t's wrapper was: cargo runs it as every compile's
    # wrapper, and tools/ci/rustc-thin-app-wrapper.sh runs whatever TILO_THIN_SCCACHE names in
    # front of the compiler, so the job's own wrapper becomes that compiler and runs each
    # compile with the flags the wrapper adds. Named relative to the tree's root, which cargo
    # resolves when it reads the setting, so the wrapper is spawned from each compile's own
    # working directory -- a registry crate's is its unpacked package, where an absolute
    # /proc/self/cwd path names nothing. Cargo hashes the resolved path into a crate's
    # `-C metadata`, and the job's tree is at one path for every job.
    export TILO_THIN_SCCACHE=$RUSTC_WRAPPER
    unset RUSTC_WRAPPER
    wrapper_config=(--config 'build.rustc-wrapper="tools/ci/rustc-thin-app-wrapper.sh"')
fi
message_format=()
if [ "$BUILD_PHASE" != verify ] && [ -n "${SDK_COMPILER_UNITS:-}" ]; then
    message_format=(--message-format=json-render-diagnostics)
    # Keep the actual unit identities on the producing machine; no runtime bytes change.
    exec 3>&1
    exec > >(tee "$SDK_COMPILER_UNITS" >&3)
    sdk_compiler_stream_pid=$!
fi
keep_symbols=()
[ "$strip" = none ] && keep_symbols=(--config "profile.$PROFILE.strip=\"none\"")
if [ "$BUILD_PHASE" != verify ]; then
# Paths here stay relative to the tree's root -- this script cd's to it first --
# because a Cargo front end may build the tree where it stages it, and an
# absolute path from this checkout does not exist there.
#
# Cargo hashes the workspace wrapper's path into every workspace crate's
# `-C metadata`, and so into the crate hashes and symbol names of the runtime and
# of everything built on a workspace crate. A checkout's absolute path there made
# two builds of the same sources give different runtimes wherever the tree sat
# (and every app and layer that names the runtime changed with it). Cargo runs a
# workspace crate's compiler in the workspace root, so the wrapper is named
# through the compiler process's own working directory: one path for every
# checkout (THIN_APP_WRAPPER, which tools/ci/thin-app/* compare against).
thin_build() {
    "${CARGO:-cargo}" build --locked --profile "$PROFILE" --features "$feature_csv" "${extra_cargo_args[@]}" \
        "${wrapper_config[@]}" \
        --config "env.TILO_THIN_BIN_CRATES=\"$thin_crates\"" \
        --config "env.TILO_THIN_OPTIMIZE=\"$optimize\"" \
        --config "env.TILO_THIN_ENTRY_ENGINES=\"$entry_engines\"" \
        ${app_profiles[@]+"${app_profiles[@]}"} ${keep_symbols[@]+"${keep_symbols[@]}"} \
        -p runtime-dylib "${packages[@]}" "$@"
}
thin_build ${message_format[@]+"${message_format[@]}"} "${build_targets[@]}"
# The runtime's lazy loader is linked in by the wrapper, which Cargo does not fingerprint: a kept
# build serves the runtime linked by the loader it had, and a missing media library aborted the
# apps instead of being refused. The built dylib says whether it carries the loader's answer; one
# that does not was linked before the change, and the runtime is linked again.
runtime_dylib="$TARGET_DIR/$PROFILE/libruntime_dylib.so"
if [[ -f $runtime_dylib ]] && ! nm -D --defined-only "$runtime_dylib" | grep -q ' tilo_lazy_probe$'; then
    echo "relinking the runtime: its lazy loader changed" >&2
    "${CARGO:-cargo}" clean --quiet -p runtime-dylib
    thin_build ${message_format[@]+"${message_format[@]}"} "${build_targets[@]}"
fi
fi
if [ "$BUILD_PHASE" = build ]; then
    if [ -n "${SDK_COMPILER_UNITS:-}" ]; then
        exec 1>&3 3>&-
        wait "$sdk_compiler_stream_pid"
    fi
    printf 'thin graph compiled; native verification still required\n'
    exit 0
fi

# A Rust dylib mismatch is not reliably rejected by the ELF linker: symbol
# names include crate hashes, so an app built against a second feature-unified
# dependency can retain undefined symbols and fail only when the loader starts
# it. Resolve every selected binary against this exact runtime now, before it
# can be signed or published. `--help` is intentionally not assumed to be a
# supported app argument; reaching main (any status except the loader's 127)
# is enough for this ABI check.
rust_target_libdir=$(rustc --print target-libdir)
# An object's dynamic section, read whole before it is searched: with
# pipefail, `readelf | grep -q` fails whenever grep stops at its match while
# readelf is still writing (SIGPIPE), which reported a correctly built object
# as wrongly built.
dynamic_section() {
    readelf -dW "$1"
}
# The shared runtime's relocations run in every app process; the
# wrapper packs them. Without RELR it was linked without the wrapper.
grep -Fq '(RELR)' <<<"$(dynamic_section "$TARGET_DIR/$PROFILE/libruntime_dylib.so")" || {
    echo "libruntime_dylib.so was not linked through rustc-thin-app-wrapper.sh (no RELR)" >&2
    exit 1
}
# The runtime and its engines bind their own data symbols at link time
# (-Bsymbolic). A copy relocation would give the object holding it a second
# copy of such a static that the library's own code never sees; Rust reaches
# another object's data through the GOT, so one means a changed toolchain.
no_copy_relocations() {
    if grep -Eq 'R_[A-Z0-9_]+_COPY' <<<"$(readelf -rW "$1")"; then
        echo "$1 has copy relocations; the shared runtime's -Bsymbolic link needs none" >&2
        exit 1
    fi
}
for index in "${!binaries[@]}"; do
    binary=${binaries[$index]}
    crate=${selected_crates[$index]}
    # An app whose `thin` feature was not applied still links and runs, but
    # carries its own static copy of the runtime (tens of MiB). Cargo silently
    # routes `<package>/thin` to a dependency when the package has one keyed by
    # its own name, so name the cause here rather than at the tapp size limit.
    # An app run from its engine library (Settings) links the runtime through
    # that library: its binary uses nothing of the runtime itself, so the
    # linker keeps only the engine.
    binary_dynamic=$(dynamic_section "$TARGET_DIR/$PROFILE/$binary")
    links_runtime=0
    if grep -Fq '[libruntime_dylib.so]' <<<"$binary_dynamic"; then
        links_runtime=1
    else
        while read -r engine; do
            [ -f "$TARGET_DIR/$PROFILE/$engine" ] || continue
            if grep -Fq '[libruntime_dylib.so]' <<<"$(dynamic_section "$TARGET_DIR/$PROFILE/$engine")"; then
                links_runtime=1
            fi
        done < <(grep -Eo '\[libtilo_[a-z0-9_]+_engine\.so\]' <<<"$binary_dynamic" | tr -d '[]')
    fi
    (( links_runtime )) || {
        echo "thin app does not link libruntime_dylib.so: $binary" >&2
        echo "its <package>/thin feature was not applied; a dependency keyed by the package's own name claims it" >&2
        exit 1
    }
    # Only rustc-thin-app-wrapper.sh asks for packed relative relocations, so
    # their absence means the tapp crate compiled at the profile's speed
    # settings instead, megabytes larger and caught otherwise only at the tapp
    # size limit.
    grep -Fq '(RELR)' <<<"$binary_dynamic" || {
        echo "thin app was not compiled through rustc-thin-app-wrapper.sh: $binary" >&2
        exit 1
    }
    no_copy_relocations "$TARGET_DIR/$PROFILE/$binary"
    loader_arguments=(--help)
    set +e
    # Every symbol bound at exec, whatever the app was linked with: the
    # runtime keeps only what something exported reaches, so a missing one
    # fails here rather than at first use.
    LD_BIND_NOW=1 LD_LIBRARY_PATH="$TARGET_DIR/$PROFILE:$rust_target_libdir" \
        "$TARGET_DIR/$PROFILE/$binary" "${loader_arguments[@]}" \
        >/dev/null 2>"$TARGET_DIR/$PROFILE/.${crate}.loader-check.err"
    status=$?
    set -e
    if (( status == 127 )) || grep -Eq 'symbol lookup error|undefined symbol|error while loading shared libraries' \
        "$TARGET_DIR/$PROFILE/.${crate}.loader-check.err"; then
        cat "$TARGET_DIR/$PROFILE/.${crate}.loader-check.err" >&2
        echo "thin app/runtime ABI mismatch: $binary" >&2
        exit 1
    fi
    rm -f "$TARGET_DIR/$PROFILE/.${crate}.loader-check.err"
done

# The list written last is what packaging folds into the runtime bundle
# (dist/apps/package-apps.sh, os/Containerfile, os/dev/assemble-app-runtime.py):
# one library file name a line, beside libruntime_dylib.so. An engine library
# chains on another engine library (Typst's highlight and wasm engines among
# them), and the bundle carries what the built libraries
# name: the list is their DT_NEEDED closure, so an engine that only another
# engine loads ships with it.
engine_list="$TARGET_DIR/$PROFILE/runtime-engines"
rm -f "$engine_list"
listed=()
for engine in ${engines[@]+"${engines[@]}"}; do
    library="lib${engine//-/_}.so"
    [ -f "$TARGET_DIR/$PROFILE/$library" ] \
        || { echo "runtime engine $engine did not produce $library" >&2; exit 1; }
    listed+=("$library")
done
index=0
while (( index < ${#listed[@]} )); do
    library=${listed[index]}
    index=$((index + 1))
    while IFS= read -r needed; do
        case $needed in libtilo_*_engine.so) ;; *) continue ;; esac
        case " ${listed[*]} " in *" $needed "*) continue ;; esac
        [ -f "$TARGET_DIR/$PROFILE/$needed" ] || {
            echo "runtime engine $library needs $needed, which this build did not produce" >&2
            exit 1
        }
        listed+=("$needed")
    done < <(dynamic_section "$TARGET_DIR/$PROFILE/$library" \
        | sed -n 's/.*(NEEDED).*\[\([^]]*\)\].*/\1/p')
done
# A Rust dylib carries its crate metadata (`.rustc`) for the crates that
# compile against it, and those compile and link against Cargo's own copy under
# deps/, which keeps it. The copy that ships is only ever loaded, by its app or
# by another engine, and the loader never reads the metadata: it leaves it out.
# It was most of the Browser's engine, 272 KB of 462 KB. The copy is written
# beside the shipped file and renamed over it, before the checks below run each
# engine from it.
for library in "${listed[@]}"; do
    shipped="$TARGET_DIR/$PROFILE/$library"
    objcopy --remove-section=.rustc "$shipped" "$shipped.shipped"
    mv -f "$shipped.shipped" "$shipped"
done
# Each engine must link this runtime through the wrapper and run against it.
for library in "${listed[@]}"; do
    engine=${library#lib}
    engine=${engine%.so}
    engine=${engine//_/-}
    library_dynamic=$(dynamic_section "$TARGET_DIR/$PROFILE/$library")
    grep -Fq '[libruntime_dylib.so]' <<<"$library_dynamic" || {
        echo "runtime engine $library does not link libruntime_dylib.so; it would carry its own copy of the shared crates" >&2
        exit 1
    }
    grep -Fq '(RELR)' <<<"$library_dynamic" || {
        echo "runtime engine $library was not linked through rustc-thin-app-wrapper.sh (no RELR)" >&2
        exit 1
    }
    no_copy_relocations "$TARGET_DIR/$PROFILE/$library"
    check="$TARGET_DIR/$PROFILE/$engine-check"
    [ ! -x "$check" ] \
        || LD_LIBRARY_PATH="$TARGET_DIR/$PROFILE:$rust_target_libdir" "$check" || {
        echo "runtime engine $library does not run against this runtime ($engine-check failed)" >&2
        exit 1
    }
done
if ((${#listed[@]})); then
    printf '%s\n' "${listed[@]}" | LC_ALL=C sort > "$engine_list"
else
    : > "$engine_list"
fi
engine_count=${#listed[@]}

printf 'built %s thin tapp apps with %s and %s runtime engines\n' \
    "${#binaries[@]}" "$TARGET_DIR/$PROFILE/libruntime_dylib.so" "$engine_count"

# The producer may capture the unit stream immediately after this script exits.
# Join its writer rather than exposing a still-being-written inventory.
if [ "$BUILD_PHASE" != verify ] && [ -n "${SDK_COMPILER_UNITS:-}" ]; then
    exec 1>&3 3>&-
    wait "$sdk_compiler_stream_pid"
fi
