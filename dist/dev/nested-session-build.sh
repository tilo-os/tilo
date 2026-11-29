#!/usr/bin/env bash
# Build everything dist/dev/nested-session.sh runs, into one directory: the
# host programs (the session, launcher, installer, packager, runtime-bundle tool,
# model gateway, the ush supervisor, tilo-control
# fixture, and the stand-in mail server a user story starts beside its
# shells), the `tilolang` CLI (`tilolang dev --session` installs into the
# session), the thin apps, the tilolang runtime binary (crates/lang/tilolang-process,
# which nested-session.sh bakes into the tilolang runtime bundle), the shared
# runtime library they link and
# its engines, the Rust standard library that runtime was linked against, the
# env-runtime image Terminal's environments start from, and the build
# environment's dbus-daemon (nested-session-bus) for hosts that have none.
#
# The thin apps and libruntime_dylib.so must come from one Cargo graph (a
# Rust dylib's symbols carry crate hashes), so one run of this script builds
# them together.
#
# Usage:
#   dist/dev/nested-session-build.sh [OUT]      build into OUT (replaced), by
#                                               default the target directory's
#                                               nested-session
#   dist/dev/nested-session-build.sh --apps     print the apps it builds
#   dist/dev/nested-session-build.sh --program NAME
#                                               build the one program NAME of
#                                               the session's build (tilo-session,
#                                               tilo-runtime, tilolang, ...) and
#                                               put it in place in the existing
#                                               build: `cargo headless swap`
#
# The env-runtime is sealed from the tree built from the tree's own RPM package set, as a run's dev images get
# theirs: TILO_ENV_RUNTIME_TREES names the directory holding
# env-runtime-tree-ARCH.tar, which the image-env-runtime-dev-tree check
# publishes. Without it the script stops rather than resolving a registry
# image by name, which is egress no check pins.
#
# With Browser among the apps, the Chromium engine it renders with is staged
# in chromium-engine/, which nested-session.sh signs as the engine runtime. It
# comes from the chromium-engine check's output where TILO_CHROMIUM_ENGINE
# names it (scripts/browser/build-host.py, CMake and the pinned CEF SDK, which
# that check builds once for every tree); a developer's run builds it here.
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)
# Directory names under apps/. The session installs these or a subset.
# TILO_NESTED_APPS builds fewer (a list of the same names, possibly empty):
# `tilolang run` needs none of them, only the runtime and the tilolang binary.
# A tilolang package (`apps/tl/<name>`) may be named too: it builds no thin
# app, and the session builds its package from the runtime this build bakes.
apps=${TILO_NESTED_APPS-"files"}
if [[ ${1:-} == --apps ]]; then
    printf '%s\n' "$apps"
    exit 0
fi
program=
if [[ ${1:-} == --program ]]; then
    program=${2:?--program needs the NAME of a program in the session build}
    shift 2
fi
(($# <= 1)) || { echo "usage: nested-session-build.sh [OUT] | --apps | --program NAME" >&2; exit 2; }
out=${1:+$(realpath -m "$1")}
cd "$repo_root"
arch=$(uname -m)
env_runtime_trees=
if [[ -n ${TILO_ENV_RUNTIME_TREES:-} ]]; then
    env_runtime_trees=$(realpath -m "$TILO_ENV_RUNTIME_TREES")
    [[ -f $env_runtime_trees/env-runtime-tree-$arch.tar && -f $env_runtime_trees/env-runtime-rpms-$arch.txt ]] \
        || { echo "no env-runtime tree for $arch in $env_runtime_trees" >&2; exit 1; }
fi
target=$(realpath -m "${CARGO_TARGET_DIR:-target}")
# The Rust apps among those asked for (a directory under apps/ with a manifest): a tilolang app
# builds nothing here, as the session builds its package from the runtime this build bakes.
rust_apps=()
for app in $apps; do
    if [[ -f apps/$app/tilo-app.toml ]]; then rust_apps+=("$app"); fi
done
# A person's checkout with t at hand takes the whole build from the `nested-session` check, which
# builds this default app set on t from the tree as it stands here, local edits included, and
# answers at once when nothing it reads changed. Nothing compiles on this machine, and the
# build is the one every other checkout of this state shares. Tilolang apps need nothing beyond
# it; a build of other Rust apps (TILO_NESTED_APPS) is made below.
if [[ -z $program && -z ${T_RUN_ID:-}${T_COMMIT:-} && -z $env_runtime_trees && ${#rust_apps[@]} -eq 0 ]] \
    && command -v t >/dev/null; then
    out=${out:-$target/nested-session}
    # One fetched copy for every checkout of this account, kept from one fetch to the next: t
    # brings only the files that are not there already (a build is 2.2 GiB, of which another
    # commit's build changes a few programs), writing each aside and moving it in place, so a
    # session running from an earlier build is never changed under. A new worktree takes its
    # build in seconds rather than downloading it whole. One checkout fetches at a time.
    fetched=${XDG_CACHE_HOME:-$HOME/.cache}/tilo/nested-session.t
    mkdir -p "$fetched"
    # Where a checkout kept a copy of its own before.
    rm -rf "$target/nested-session.t" "$target/nested-session.fetching"
    exec 8>"$fetched.lock"
    flock 8
    echo "==> building the session on t (the nested-session check)" >&2
    listing=$target/nested-session.files
    mkdir -p "$target"
    t outputs nested-session --to "$fetched" --json > "$listing" \
        || { echo "t gave no session build; see \`t log nested-session\`" >&2; exit 1; }
    built=$fetched/target/nested-session
    [[ -d $built/bin ]] || { echo "no session build in what t gave ($fetched)" >&2; exit 1; }
    rm -rf "$out"
    mkdir -p "$out"
    # Exactly this build's files, which the fetched copy holds beside other builds' leftovers:
    # hard links, no bytes copied, and the next fetch replaces a file rather than writing into
    # it, so what the session runs from stays as it was.
    jq -rs --arg built "$built/" 'map(select(type == "object" and has("files"))) | last | .files[]
        | select(startswith($built)) | ltrimstr($built)' "$listing" > "$listing.rel"
    [[ -s $listing.rel ]] || { echo "t listed no file of the session build ($listing)" >&2; exit 1; }
    (cd "$built" && xargs -d '\n' cp -l --parents -t "$out" < "$listing.rel" 2>/dev/null) \
        || (cd "$built" && xargs -d '\n' cp -p --reflink=auto --parents -t "$out" < "$listing.rel")
    exec 8>&-
    # t built it from this tree as it stands, so it is this tree's build: recorded here, as t's
    # job records none (below).
    "$repo_root/dist/dev/build-provenance.sh" write "$out" "$out/thin-app"
    echo "==> the session build is in $out" >&2
    exit 0
fi
# One program builds no env-runtime: the build it goes into has one.
if [[ -z $env_runtime_trees && -z $program ]]; then
    # A person's checkout takes the tree that check published for this commit, through t,
    # which builds it first if no run has: one command, `cargo headless`, works from a
    # checkout. A t job never fetches: its needs hand it the tree, and nothing it reaches
    # may be unpinned.
    if [[ -n ${T_RUN_ID:-}${T_COMMIT:-} ]] || ! command -v t >/dev/null; then
        echo 'the env-runtime tree comes from the image-env-runtime-dev-tree check; run through `t test nested-session` or `t exec --needs nested-session`' >&2
        exit 1
    fi
    fetched=$target/env-runtime-dev-trees/$arch
    if [[ ! -f $fetched/.complete ]]; then
        echo "==> fetching the env-runtime tree for $arch from t (image-env-runtime-dev-tree-$arch)" >&2
        rm -rf "$fetched"
        mkdir -p "$fetched"
        t outputs "image-env-runtime-dev-tree-$arch" --to "$fetched" >&2 \
            || { echo "t gave no env-runtime tree; see t log image-env-runtime-dev-tree-$arch" >&2; exit 1; }
        touch "$fetched/.complete"
    fi
    tree=$(find "$fetched" -name "env-runtime-tree-$arch.tar" -print -quit)
    [[ -n $tree && -f $(dirname "$tree")/env-runtime-rpms-$arch.txt ]] \
        || { echo "no env-runtime tree for $arch in what t gave ($fetched)" >&2; exit 1; }
    env_runtime_trees=$(dirname "$tree")
fi
out=${out:-$target/nested-session}
# Build scripts fetch their test assets into the build directory; on t the
# sources are read-only.
export TILO_TEST_ASSET_CACHE=${TILO_TEST_ASSET_CACHE:-$target/test-assets}

# The thin apps' graph shares no compiled unit with the host programs' (its
# profile, features and wrapper differ), and each build spends minutes on a few
# large crates (tilo-ui, the session) with most cores idle: one after another, the
# job used a third of its cores. So the thin build runs beside the host and
# tilolang-process builds, under one jobserver holding the job's cores: together they never
# run more compilers (or take more memory) than one build of that width would.
jobs=${CARGO_BUILD_JOBS:-$(nproc)}
mkdir -p "$target"
jobserver=$target/nested-session.jobserver
rm -f "$jobserver"
mkfifo "$jobserver"
exec 9<>"$jobserver"
# Each cargo keeps one implicit token; the fifo holds the rest.
if (( jobs > 2 )); then head -c $((jobs - 2)) /dev/zero | tr '\0' + >&9; fi
export MAKEFLAGS="-j$jobs --jobserver-auth=fifo:$jobserver"
# Per-unit timings of every build, staged beside the programs: what the
# session's rebuild spends its time on.
timings=$target/cargo-timings
rm -rf "$timings"

# --- Host programs -----------------------------------------------------------
# Release optimisation without the shipped profile's fat LTO and single
# codegen unit, whose link alone takes tens of minutes on every session change.
# No line tables: release strips debug information from the binaries anyway.
# `dev-overrides` lets the session mint a throwaway identity and serve the
# control socket, and lets the launcher and installer take the runtime and
# trust inputs from the session's state directory (the installer installs the
# session's own builds, signed with its key, under the local-build size
# ceiling: package_store::size_limit). Never ship it.
profile_args() {
    printf '%s\n' --profile "$1" \
        --config "profile.$1.inherits=\"release\"" --config "profile.$1.lto=false" \
        --config "profile.$1.codegen-units=16" --config "profile.$1.incremental=true" \
        --config "profile.$1.debug=false"
}
# Each line of a build's output carries its name, as the builds interleave.
label() { sed -u "s/^/$1: /"; }
host_profile=nested
# The staged session runs under the machine's own device daemon where a check installs
# the system unit (`tools/ci/app-walk.sh`), and starts none of its own; this build starts
# no daemon either way.
#
# tilo-runtime is the agent's end of the session's MCP server
# (`tilo-runtime --connect`), so a check that drives the session as an
# admitted agent runs against the staged build without building its own.
# tilo-unlock-helper is what checks the person's password at the lock screen,
# the one a device installs: a check that runs the session as a machine's
# account installs it where the session looks for it, and the session locks.
host_bins=(tilo-session tilo-runtime tilo-launcher tilo-install tilo-app-package tilo-runtime-bundle
           tilo-model-gateway tilo-ush tilo-control tilolang-process tilolang tilolang-std nested-session-bus
           fs projector-stand-in fake-model-providers tilo-unlock-helper)
build_host() {
    local args
    mapfile -t args < <(profile_args "$host_profile")
    # The session, the launcher and the installer read the session's own
    # inputs (system interfaces, runtimes, trust) through the crates they
    # share, whose `dev-overrides` features unify only when the three build
    # together under the plain feature name: a `package/feature` form leaves
    # the session reading the host's declarations through a remote builder.
    build_host_overridden "${args[@]}" || return 1
    build_host_tools "${args[@]}" || return 1
    build_host_ush "${args[@]}" || return 1
    build_host_examples "${args[@]}" || return 1
    build_host_gateway "${args[@]}"
}
build_host_overridden() {
    cargo build --locked --timings "$@" \
        -p tilo-session --bin tilo-session \
        -p tilo-daemon --bin tilo-runtime \
        -p launcher --bin tilo-launcher \
        -p install --bin tilo-install \
        --features dev-overrides
}
build_host_tools() {
    cargo build --locked --timings "$@" \
        -p tilo-app-package-cli --bin tilo-app-package \
        -p tilo-runtime-bundle --bin tilo-runtime-bundle \
        -p tilo-control --bin tilo-control \
        -p tilo-fs --bin fs \
        -p projector-stand-in --bin projector-stand-in \
        -p fake-model-providers --bin fake-model-providers \
        -p nested-session-bus --bin nested-session-bus \
        -p tilo-unlock-helper --bin tilo-unlock-helper
}
build_host_ush() {
    # The supervisor reads the session's own system store, the one nested-session.sh
    # installs the env-runtime into: a device's supervisor reads /usr/share/tilo-apps,
    # and without `dev-overrides` this one would read that path on the developer's
    # machine and open no shell. Its own build, as the trio above, so the plain
    # feature name reaches the packages it shares.
    cargo build --locked --timings "$@" \
        -p ush --bin tilo-ush --features dev-overrides
}
build_host_examples() {
    # The stand-in mail server a user story rehearses connecting a mail account against: the
    # example a tilo.sh stack starts as mail-stand-in, so a story in a shell can start it beside
    # the session without a stack (stories/shell/mail-password.py).
    cargo build --locked --timings "$@" \
        -p tilo-account-probe --example mail_stand_in || return 1
    # The iCloud-shaped double: the same mail servers beside a linked CalDAV server under one
    # app password, so a story rehearses one connect feeding Mail and Calendar.
    cargo build --locked --timings "$@" \
        -p tilo-account-probe --example icloud_double || return 1
    # The power authorities a session serves on its own system bus, for a machine with no battery,
    # no platform profile and no polkit behind them (a check's VM,
    # crates/os/power/examples/fake_power.rs).
    cargo build --locked --timings "$@" \
        -p tilo-power-mgmt --example fake_power
}
build_host_gateway() {
    # The gateway, on a build of its own: its binary needs `server`, which no
    # longer comes from building beside the session, and the session's gateway
    # runs with the features the workspace builds it with.
    cargo build --locked --timings "$@" \
        -p tilo-model-gateway --bin tilo-model-gateway \
        --features server,host-backend,local-models,runtime-client
}
# The audio service is a helper the session starts from beside its own executable. A session
# without it is a desktop with no sound, so the dev session installs it.
#
# In a build of their own: the panel is an app whose features the session's build must not
# unify (and vice versa), and `dev-overrides` belongs to the session alone.
build_surfaces() {
    local args
    mapfile -t args < <(profile_args "$host_profile")
    cargo build --locked --timings "${args[@]}" \
        -p tilo-audio-service --bin tilo-audio
}
# The tilolang host, in a build of its own: built with the session, the features the session
# turns on in the crates both use (media, the toolkit's services) would unify into it, and its
# binary would link libraries its sandbox, the tilolang runtime on the app runtime alone, does
# not hold.
#
# Without a symbol table: the session bakes this binary into the signed runtime bundle it
# installs, and that bundle takes no binary over 64 MiB (runtime-bundle). At this profile's 16
# codegen units and no LTO its linked names alone are 19 MB of the 67 MB file, and nothing that
# reads the bundle reads them; the session's other programs keep theirs, which their crash logs
# do read.
build_tilolang_process() {
    local args
    mapfile -t args < <(profile_args "$host_profile")
    cargo build --locked --timings "${args[@]}" \
        --config "profile.$host_profile.package.tilolang-process.strip=\"symbols\"" \
        -p tilolang-process --bin tilolang-process
}
# The `tilolang` CLI authors run against the session (`tilolang dev --session`), in
# a build of its own for the same reason: its toolkit features stay out of the
# host programs and the tilolang host. `tilolang-std` beside it compiles the
# standard library the tilolang runtime bundle carries.
build_tilolang_cli() {
    local args
    mapfile -t args < <(profile_args "$host_profile")
    cargo build --locked --timings "${args[@]}" -p tilolang-cli --bin tilolang \
        -p tilolang --bin tilolang-std
}
# --- Thin apps and the shared runtime -----------------------------------------
# Resolved against the default collection's runtime, so the runtime is the one
# every app of the collection links, whichever of them the session installs.
# In the `thin-dev` profile: a development session's build, never published
# (Cargo.toml). It compiles for build speed — opt-level 1, 256 codegen units and
# incremental, no debug information — where the shipping `thin-app` profile
# optimises for size in one codegen unit, which made a one-crate change rebuild
# the whole collection for ten minutes. The session installs its apps, signed
# with its own key, under the local-build size ceiling (package_store::
# size_limit), so the larger apps are installable; dist/dev/
# tilolang-runtime-build.sh builds in the same profile, so its tilolang runtime
# links the library this session runs.
thin_profile=thin-dev
# A tilolang app (`apps/tl/<name>`) builds no thin app: it is interpreted, and
# nested-session.sh builds its signed package from the runtime it bakes here.
# Only the apps with a thin build name the catalogue.
selected=()
for app in $apps; do
    if [[ -f apps/$app/tilo-app.toml ]]; then selected+=("$app"); fi
done
packages=tilolang-process
if ((${#selected[@]})); then
    packages="$packages $(python3 tools/apps/app_release.py --apps "${selected[*]}" | jq -r '.packages | join(" ")')"
fi
runtime_plan=$(python3 tools/apps/app_release.py --collection default)
build_thin() {
    INCLUDE_PACKAGES=$(jq -r '.packages | join(" ")' <<<"$runtime_plan") \
        BUILD_PACKAGES=$packages \
        TARGET_DIR=$target PROFILE=$thin_profile \
        EXTRA_CARGO_ARGS="${EXTRA_CARGO_ARGS:+$EXTRA_CARGO_ARGS }--timings" \
        os/scripts/build-thin-apps.sh
}

# The env-runtime Terminal's environments start from, sealed with a throwaway
# key into the layout os/scripts/install-env-runtime.sh installs from, as a
# run's dev images get theirs (os/scripts/ensure-dev-env-runtime.sh): the
# session ships it in a system store of its own, with that key as the store's
# image publisher, and the ush supervisor finds it there as on a Tilo device.
# Sealing takes minutes; it needs only the host build's packer, so it runs
# beside the thin build rather than after everything.
env_runtime=$target/nested-session-env-runtime
seal_env_runtime() {
    rm -rf "$env_runtime"
    local began=$SECONDS
    bash tools/ci/publish/env-runtime.sh dev "$arch" "$env_runtime_trees" "$target/$host_profile" "$env_runtime"
    printf 'sealed the env-runtime in %s s\n' "$((SECONDS - began))"
}

# The Browser's Chromium engine (scripts/browser/build-host.py: the pinned CEF
# SDK and the native host), which the session signs as the
# `tilo-runtime/<RUNTIME_VERSION>` bundle Browser requires
# (ui::webview::chromium::runtime). The tilolang Browser (apps/tl/browser) pins
# that runtime, and a session installs it from the tree whatever app set this
# build carries, so the engine is there whenever the tree has that Browser.
# Its inputs are the CEF pin and the host's sources alone, so on t the
# `chromium-engine` check builds it once and every tree is given it
# (`TILO_CHROMIUM_ENGINE`): nothing here downloads or compiles Chromium. A
# developer's run, which no check builds it for, builds it here, again only
# when the CEF pin or the host's sources change. The key hashes the sources
# themselves: a build copy of the tree (a builder's, synced without `.git`) has
# no index to list them from.
chromium_engine=$target/nested-session-chromium
if [[ -n ${TILO_CHROMIUM_ENGINE:-} ]]; then
    chromium_runtime=$TILO_CHROMIUM_ENGINE/chromium
else
    chromium_runtime=$chromium_engine/runtime/chromium
fi
build_chromium_engine() {
    if [[ -n ${TILO_CHROMIUM_ENGINE:-} ]]; then
        [[ -x $chromium_runtime/tilo-chromium-host ]] \
            || { echo "no Chromium engine in $TILO_CHROMIUM_ENGINE" >&2; return 1; }
        echo "the Chromium engine comes from the chromium-engine check"
        return 0
    fi
    local key began=$SECONDS
    key=$( { cat scripts/browser/cef-lock.json scripts/browser/build-host.py
             find crates/engines/chromium-host/chromium crates/engines/chromium-blocker -type f -print \
                 | LC_ALL=C sort | xargs sha256sum; } \
           | sha256sum | cut -c1-64)
    if [[ -f $chromium_engine/.key && $(<"$chromium_engine/.key") == "$key" \
          && -x $chromium_engine/runtime/chromium/tilo-chromium-host ]]; then
        echo "the Chromium engine is up to date"
        return 0
    fi
    rm -rf "$chromium_engine"
    mkdir -p "$chromium_engine"
    python3 scripts/browser/build-host.py --runtime "$chromium_engine/runtime" \
        --jobs "${CARGO_BUILD_JOBS:-$(nproc)}" || return 1
    printf '%s\n' "$key" > "$chromium_engine/.key"
    printf 'built the Chromium engine in %s s\n' "$((SECONDS - began))"
}
build_host_then_tilolang() {
    build_host 2>&1 | label host || return 1
    local seal
    seal_env_runtime 2>&1 | label seal & seal=$!
    build_tilolang_process 2>&1 | label tilolang-process || { wait "$seal"; return 1; }
    build_tilolang_cli 2>&1 | label tilolang || { wait "$seal"; return 1; }
    wait "$seal"
}

# One program, built as the whole build builds it and put in place in the build there is: a
# session started on that build runs the edit after its next start. Each file is written aside
# and moved in place, so a program running from the build, or the fetched build it links to, is
# never written into. The build is then recorded as this tree's: the person who asked for this
# program said that is where the edit is.
if [[ -n $program ]]; then
    out=${out:-$target/nested-session}
    [[ -d $out/bin ]] || { echo "no session build in $out to put $program in: run \`cargo headless\` first" >&2; exit 1; }
    mapfile -t args < <(profile_args "$host_profile")
    built=$target/$host_profile/$program
    case $program in
        tilo-session|tilo-runtime|tilo-launcher|tilo-install) build_host_overridden "${args[@]}" ;;
        tilo-app-package|tilo-runtime-bundle|tilo-control|fs|projector-stand-in|fake-model-providers|nested-session-bus|tilo-unlock-helper)
            build_host_tools "${args[@]}" ;;
        tilo-ush) build_host_ush "${args[@]}" ;;
        mail-stand-in|icloud-double|fake-power)
            build_host_examples "${args[@]}"
            built=$target/$host_profile/examples/${program//-/_} ;;
        tilo-model-gateway) build_host_gateway "${args[@]}" ;;
        tilo-audio) build_surfaces ;;
        tilolang-process) build_tilolang_process ;;
        tilolang|tilolang-std) build_tilolang_cli ;;
        *)
            echo "$program is no program of the session's build: one of ${host_bins[*]} tilo-audio mail-stand-in icloud-double fake-power" >&2
            echo "(an app's or the shared runtime's edit is the whole build's: \`cargo headless\` again)" >&2
            exit 1 ;;
    esac
    exec 9<&-
    rm -f "$jobserver"
    for place in "$out/bin/$program" "$out/thin-app/$program"; do
        [[ -e $place ]] || continue
        cp -p "$built" "$place.swapping"
        mv -f "$place.swapping" "$place"
    done
    "$repo_root/dist/dev/build-provenance.sh" write "$out" "$out/thin-app"
    echo "==> $program is in place in $out" >&2
    exit 0
fi

pids=()
build_host_then_tilolang & pids+=($!)
(build_thin 2>&1 | label thin) & pids+=($!)
(build_surfaces 2>&1 | label surfaces) & pids+=($!)
if [[ " $apps " == *" browser "* || -f apps/tl/browser/app.tl ]]; then
    (build_chromium_engine 2>&1 | label chromium) & pids+=($!)
fi
failed=0
for pid in "${pids[@]}"; do wait "$pid" || failed=1; done
exec 9<&-
rm -f "$jobserver"
unset MAKEFLAGS
(( failed == 0 )) || { echo "a nested-session build failed (see above)" >&2; exit 1; }

# --- Stage ----------------------------------------------------------------------
rm -rf "$out"
mkdir -p "$out/bin" "$out/thin-app"
# The product fonts, materialized here, where the build may reach the release store: a session
# started from this build (an app walk's, in a VM that reaches nothing) sets its text in these
# and never fetches a font of its own, whichever pinned version the tree names. On t the
# `nested-session-fonts` check fetches and materializes them once (`TILO_NESTED_FONTS`), so this
# build reaches no network of its own; a developer's run, which no check answers, fetches here.
if [[ -n ${TILO_NESTED_FONTS:-} ]]; then
    [[ -d $TILO_NESTED_FONTS ]] || { echo "no fonts in $TILO_NESTED_FONTS" >&2; exit 1; }
    cp -rp "$TILO_NESTED_FONTS" "$out/fonts"
else
    python3 tools/font-catalog.py prepare crates/ui/ui-core/assets/fonts "$out/fonts" --scope product
fi
for name in "${host_bins[@]}"; do cp -p "$target/$host_profile/$name" "$out/bin/"; done
# The session's audio service, which it starts from beside its own executable under the name the
# OS image installs it as.
cp -p "$target/$host_profile/tilo-audio" "$out/bin/"
# The stand-in mail server a user story starts beside its shells, under the name that says what
# it is (the stack stages the same example as `mail-stand-in`).
cp -p "$target/$host_profile/examples/mail_stand_in" "$out/bin/mail-stand-in"
cp -p "$target/$host_profile/examples/icloud_double" "$out/bin/icloud-double"
cp -p "$target/$host_profile/examples/fake_power" "$out/bin/fake-power"
# Cargo writes the timings where it ran; a build forwarded to a builder leaves none here.
[[ ! -d $timings ]] || cp -rp "$timings" "$out/timings"
cp -p "$target/$thin_profile/libruntime_dylib.so" "$target/$thin_profile/runtime-engines" "$out/thin-app/"
while IFS= read -r file; do
    cp -p "$target/$thin_profile/$file" "$out/thin-app/"
done < <(cat "$target/$thin_profile/runtime-engines"
         echo tilolang-process
         ((${#selected[@]})) && python3 tools/apps/app_release.py --apps "${selected[*]}" | jq -r '.catalog[].binary')
[[ ! -d $env_runtime ]] || cp -rp "$env_runtime" "$out/env-runtime"
[[ ! -d $chromium_runtime ]] || cp -rp "$chromium_runtime" "$out/chromium-engine"
# The tree's translations, packed as the OS image packs them: every language a
# catalogue is translated into, one directory per language, beside the apps
# that read them. An app package carries its source language alone, so without
# these a session started from this build shows every app in English whatever
# language the session speaks.
python3 tools/apps/language_packs.py build . "$out/language-packs" \
    || { echo "cannot build the language packs" >&2; exit 1; }
# The runtime bundle carries the exact libstd the runtime links, so the
# session needs no local Rust toolchain.
needed_std=$(readelf -dW "$out/thin-app/libruntime_dylib.so" \
    | sed -n 's/.*Shared library: \[\(libstd-[^]]*\)\].*/\1/p')
[[ -n $needed_std ]] || { echo "libruntime_dylib.so links no libstd" >&2; exit 1; }
cp -p "$(rustc --print target-libdir)/$needed_std" "$out/thin-app/"
# The session's private D-Bus: Tilo OS hosts run their user bus on
# dbus-broker and carry no dbus-daemon, which the nested session starts one
# of per session (dist/dev/session-bus.sh). nested-session-bus carries the
# build environment's (the build image's, the same Fedora release's, linking
# only libraries every Tilo host has) inside a cargo-built executable, so it
# comes back with the other programs from a build on another machine. A build
# environment without one builds it empty, and it refuses to run.
"$out/bin/nested-session-bus" --version >/dev/null \
    || { echo "nested-session-bus carries no working dbus-daemon: build where dbus-daemon is installed" >&2; exit 1; }
printf 'staged the nested session in %s\n' "$out"
# Which tree made this build: a run that uses it without rebuilding checks this record before
# it starts, so another tree's build is refused by name rather than run as this tree's code
# (dist/dev/build-provenance.sh). The staged session directory and the staged `thin-app` copy a
# session runs apps from are recorded, and so are the build directories they came from, which a
# session of the same tree also reads directly (`shell-run.sh` runs `target/thin-dev` beside
# `target/debug`).
#
# On t (TILO_NESTED_SESSION_ON_T) nothing is recorded: the check's key, every file its job read,
# says which tree made it, and the record's digest is a hash of every file of the tree, which
# made each of them one of the build's inputs: a change to a walk's steps, a CI script or an
# interpreted app missed the build and made the session again for an hour. Whoever takes the
# build from t records it then (above).
if [[ -z ${TILO_NESTED_SESSION_ON_T:-} ]]; then
    "$repo_root/dist/dev/build-provenance.sh" write \
        "$out" "$out/thin-app" "$target/$thin_profile" "$target/$host_profile"
fi
