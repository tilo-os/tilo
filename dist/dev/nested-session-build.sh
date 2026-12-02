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
# Usage:
#   dist/dev/nested-session-build.sh [OUT]      build into OUT (replaced), by
#                                               default the target directory's
#                                               nested-session
#   dist/dev/nested-session-build.sh --apps     print the apps it builds
#   dist/dev/nested-session-build.sh --builds   print its cargo builds, one a line: the
#                                               `session-*` checks in t.toml name the same
#                                               (`cargo =`), and main builds them ahead
#   dist/dev/nested-session-build.sh --piece NAME DIR
#                                               build one of them and copy its programs
#                                               into DIR: what its `session-*` check runs
#   dist/dev/nested-session-build.sh --program NAME
#                                               build the one program NAME of the session's
#                                               build (tilo-session, tilo-runtime, tilolang,
#                                               ...) and put it in place in the existing
#                                               build: `cargo headless swap`
#
# The build is pieces, each made and kept by its own inputs, and an assembly of them at the end
# that copies nothing it can link:
#
#   * the programs: five cargo builds in the `lounge-local` profile, the one the local tilo.sh
#     stack's programs build in, whose features must not unify (below). On t each is a
#     `session-*` check that names its build (`cargo =`), so its job starts on the kept build
#     holding the most of its units: an edit compiles the crates it reaches and nothing else,
#     and a tree t built before answers at once.
#   * the thin runtime: the shared runtime library the apps link, its engines and the tilolang
#     runtime binary, from the `tilolang-runtime` check (dist/dev/tilolang-runtime-build.sh),
#     keyed by the crates of that graph alone. A session asked for Rust apps (TILO_NESTED_APPS)
#     builds them with the runtime here instead, as they must come from one graph.
#   * the env-runtime Terminal's environments start from: the `env-runtime-dev-ARCH` check,
#     sealed from the tree's own RPM package set with the dev key, as a run's dev images get
#     theirs. It changes only when that package set or the packer does.
#   * the Chromium engine (`chromium-engine`) and the product fonts (`nested-session-fonts`),
#     each keyed by its own pins.
#   * the translations, packed from the tree's catalogues in a few seconds wherever this runs.
#
# Where t is at hand and this is no t job, every piece is its check's outputs, fetched into a
# copy the account keeps for the checkout's commit, and nothing compiles on this machine. In a t job
# (the `nested-session` check) every piece is a need's output, named by TILO_NESTED_PIECES,
# TILO_TILOLANG_RUNTIME, TILO_ENV_RUNTIME, TILO_CHROMIUM_ENGINE and TILO_NESTED_FONTS. Without t,
# a developer's run builds every piece here, the env-runtime from the tree
# TILO_ENV_RUNTIME_TREES names.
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
print_builds=
if [[ ${1:-} == --builds ]]; then print_builds=1; shift; fi
piece=
if [[ ${1:-} == --piece ]]; then piece=${2:?--piece names a piece and a directory}; shift 2; fi
program=
if [[ ${1:-} == --program ]]; then
    program=${2:?--program needs the NAME of a program in the session build}
    shift 2
fi
(($# <= 1)) || { echo "usage: nested-session-build.sh [OUT] | --apps | --builds | --piece NAME DIR | --program NAME" >&2; exit 2; }
out=${1:+$(realpath -m "$1")}
cd "$repo_root"
arch=$(uname -m)
target=$(realpath -m "${CARGO_TARGET_DIR:-target}")
out=${out:-$target/nested-session}
# A t job: its compiles go through t's compiler cache (the wrapper every job is given, as
# os/scripts/build-thin-apps.sh tells it), and t names the run.
in_t_job=
if [[ ${RUSTC_WRAPPER:-} == /run/t/wrapper || -n ${T_RUN_ID:-} ]]; then in_t_job=1; fi
# Every piece from t: a person's checkout with t at hand, outside a t job.
from_t=
if [[ -z $in_t_job ]] && command -v t >/dev/null; then from_t=1; fi
# The Rust apps among those asked for (a directory under apps/ with a manifest): a tilolang app
# builds nothing here, as the session builds its package from the runtime this build bakes.
rust_apps=()
for app in $apps; do
    if [[ -f apps/$app/tilo-app.toml ]]; then rust_apps+=("$app"); fi
done
# Before anything builds: a t job assembling the session is handed the env-runtime by its need, and never resolves a
# registry image by name, which is egress no check pins.
if [[ -n $in_t_job && -z $piece$print_builds && -z ${TILO_ENV_RUNTIME:-}${TILO_ENV_RUNTIME_TREES:-} ]]; then
    echo 'the env-runtime comes from the env-runtime-dev check: a t job names its output in TILO_ENV_RUNTIME' >&2
    exit 1
fi
# Build scripts fetch their test assets into the build directory; on t the
# sources are read-only.
export TILO_TEST_ASSET_CACHE=${TILO_TEST_ASSET_CACHE:-$target/test-assets}
# Each line of a build's output carries its name, as the pieces build side by side.
label() { sed -u "s/^/$1: /"; }
# Wait for each piece started in the background, given as pid and name pairs: one that failed is
# named with its exit status, as a step that stops under `set -e` or keeps its output to itself
# says nothing of its own. The names of those that failed are left in `failed_pieces`.
failed_pieces=()
wait_pieces() {
    local status
    while (( $# )); do
        wait "$1" && status=0 || status=$?
        if (( status != 0 )); then
            echo "$2: failed with exit status $status" >&2
            failed_pieces+=("$2")
        fi
        shift 2
    done
    (( ${#failed_pieces[@]} == 0 ))
}

# --- Host programs -----------------------------------------------------------------------------
# The `lounge-local` profile (Cargo.toml): release optimisation, compiled incrementally in many
# codegen units and linked without LTO, the profile the local tilo.sh stack's programs build in, so
# the units the daemon's build there made are this build's too, and a one-line edit re-optimises
# the parts of the crate it touched. Optimised, because what the session runs is what a walk and a
# person time: a `dev` session took four to twenty times as long for the app walk's steps.
#
# `dev-overrides` lets the session mint a throwaway identity and serve the control socket, and
# lets the launcher and installer take the runtime and trust inputs from the session's state
# directory (the installer installs the session's own builds, signed with its key, under the
# local-build size ceiling: package_store::size_limit). Never ship it. The session, the launcher,
# the installer, the daemon and the supervisor read those inputs through the crates they share, so
# they build in one graph, where the feature reaches every one of them.
#
# `tilo` is the CLI a person and an agent drive the session with (`cargo headless --apps X` opens
# X with `tilo open X` before it is ready).
#
# tilo-runtime is the agent's end of the session's MCP server (`tilo-runtime --connect`), so a
# check that drives the session as an admitted agent runs against the staged build without
# building its own. tilo-unlock-helper is what checks the person's password at the lock screen,
# the one a device installs. The model gateway's binary needs `server`, and the session's gateway
# runs with the features a workspace image builds it with.
host_build=(
    -p tilo-session --bin tilo-session
    -p tilo-daemon --bin tilo-runtime
    -p launcher --bin tilo-launcher
    -p package-actions --bin app
    -p ush --bin tilo-ush
    -p tilo-app-package-cli --bin tilo-app-package
    -p tilo-runtime-bundle --bin tilo-runtime-bundle
    -p tilo-control --bin tilo-control
    -p tilo-cli --bin tilo
    -p tilo-fs --bin fs
    -p projector-stand-in --bin projector-stand-in
    -p fake-model-providers --bin fake-model-providers
    -p nested-session-bus --bin nested-session-bus
    -p tilo-unlock-helper --bin tilo-unlock-helper
    -p tilo-model-gateway --bin tilo-model-gateway
    --features "tilo-session/dev-overrides,tilo-daemon/dev-overrides,launcher/dev-overrides,package-actions/dev-overrides,ush/dev-overrides,tilo-model-gateway/server,tilo-model-gateway/host-backend,tilo-model-gateway/local-models,tilo-model-gateway/runtime-client"
)
# The tilolang host, in a build of its own: built with the session, the features the session turns
# on in the crates both use (media, the toolkit's services) would unify into it, and its binary
# would link libraries its sandbox, the tilolang runtime on the app runtime alone, does not hold.
tilolang_build=(-p tilolang-process --bin tilolang-process)
# The `tilolang` CLI authors run against the session (`tilolang dev --session`), and
# `tilolang-std`, which compiles the standard library the tilolang runtime bundle carries: their
# toolkit features stay out of the host programs and the tilolang host.
cli_build=(-p tilolang-cli --bin tilolang -p tilolang --bin tilolang-std)
# The audio service, which the session starts from beside its own executable: a session without
# it is a desktop with no sound. The panel is an app whose features the session's build must not
# unify, and `dev-overrides` belongs to the session alone.
audio_build=(-p tilo-audio-service --bin tilo-audio)
# Stand-ins a user story starts beside the session: the mail server and the iCloud-shaped double a
# story connects an account against (stories/shell/mail-password.py), and the power authorities a
# session serves on its own system bus for a machine with no battery and no polkit
# (crates/os/power/examples/fake_power.rs). Examples build with their packages' dev-dependencies,
# whose test features (tilo-ui-base's fixture fonts among them) must not unify into the session.
examples_build=(-p tilo-account-probe --example mail_stand_in --example icloud_double
                --example speed_double -p tilo-power-mgmt --example fake_power)
# TILO_NESTED_PROFILE=dev builds them in `dev` instead, the profile every test and lint build
# compiles in: a session that runs slowly, for a debugger.
profile=${TILO_NESTED_PROFILE:-lounge-local}
case $profile in
    lounge-local) host_dir=$target/lounge-local ;;
    dev) host_dir=$target/debug ;;
    *) echo "TILO_NESTED_PROFILE is lounge-local or dev, not $profile" >&2; exit 2 ;;
esac
profile_args=()
[[ $profile == dev ]] || profile_args=(--profile "$profile")
# What the session's directory holds of each build: cargo's file under the profile's directory,
# and the name the session runs it under.
pieces=(host tilolang cli audio examples)
host_files=(tilo-session tilo-runtime tilo-launcher app tilo-ush tilo-app-package
            tilo-runtime-bundle tilo-control tilo fs projector-stand-in fake-model-providers
            nested-session-bus tilo-unlock-helper tilo-model-gateway)
tilolang_files=(tilolang-process)
cli_files=(tilolang tilolang-std)
audio_files=(tilo-audio)
examples_files=(examples/mail_stand_in:mail-stand-in examples/icloud_double:icloud-double
                examples/speed_double:speed-double examples/fake_power:fake-power)
# Copies piece NAME's programs out of the profile's directory into DIR, each under its name in the
# session. Copied, never linked or moved: cargo's own files stay as cargo wrote them, so the build
# t keeps of a check finds them fresh. Their modes and times are kept, not their owner: a file the
# kept build the job started on gave it is another account's.
copy_piece() {
    local name=$1 to=$2 file
    local -n files="${name}_files"
    mkdir -p "$to"
    for file in "${files[@]}"; do cp --preserve=mode,timestamps "$host_dir/${file%%:*}" "$to/${file#*:}"; done
    unset -n files
}
# Main keeps these builds of its newest head before anyone asks: the `session-*` families in t.toml
# build the same packages with the same features (`on = ["warm"]`), so a checkout made from main
# finds every unit compiled and its own build has nothing to do.
if [[ -n $print_builds ]]; then
    for name in "${pieces[@]}"; do
        declare -n args="${name}_build"
        printf '%s\n' "${profile_args[*]} ${args[*]}"
        unset -n args
    done
    exit 0
fi
# One piece alone, as its check on t builds it: that check's `cargo` names this very build, so t
# starts its job on the kept build holding the most of its units and keeps the job's build for the
# next, and the check's outputs are the programs copied out of it.
if [[ -n $piece ]]; then
    to=$(realpath -m "${1:?--piece $piece needs a directory}")
    declare -n args="${piece}_build" 2>/dev/null || { echo "no piece $piece: ${pieces[*]}" >&2; exit 2; }
    [[ -v args[@] ]] || { echo "no piece $piece: ${pieces[*]}" >&2; exit 2; }
    cargo build --locked "${profile_args[@]}" "${args[@]}"
    rm -rf "$to"
    copy_piece "$piece" "$to"
    printf 'copied the %s piece into %s\n' "$piece" "$to"
    exit 0
fi
# Where each piece's programs are, under the names the session runs them by: a t job's needs
# (TILO_NESTED_PIECES, the `session-*` checks' outputs), or a person's fetch of those checks from t.
# Without either, they are cargo's files under the profile's directory, built here.
pieces_from=
if [[ -n ${TILO_NESTED_PIECES:-} ]]; then pieces_from=$TILO_NESTED_PIECES/
elif [[ -n $from_t ]]; then pieces_from=$target/session-parts/session-; fi
piece_dir() { printf '%s%s\n' "$pieces_from" "$1"; }
# The five builds. With t at hand each is its `session-*` check, started on t's kept build of its
# units and fetched as the check's outputs; here they share the machine's cores through one
# jobserver, so they never run more compilers than one build of that width would.
build_piece() {
    local name=$1
    if [[ -n $from_t ]]; then
        from_kept "session-$name" "session-pieces/$name" >/dev/null \
            || from_check "session-$name" "session-pieces/$name" >/dev/null
    else
        local -n args="${name}_build"
        cargo build --locked "${profile_args[@]}" "${args[@]}"
    fi
}
build_host() {
    # A t job given the pieces by its needs compiles none of them.
    [[ -z ${TILO_NESTED_PIECES:-} ]] || return 0
    local started=() name
    for name in "${pieces[@]}"; do
        (build_piece "$name" 2>&1 | label "$name"; exit "${PIPESTATUS[0]}") & started+=("$!" "$name")
    done
    wait_pieces "${started[@]}"
}


# --- The thin runtime -------------------------------------------------------------------------
# The shared runtime library every thin app and the tilolang runtime link, its engines, the
# tilolang runtime binary and the exact libstd they link, in the `thin-dev` profile (Cargo.toml),
# resolved against the default collection's native apps: the `tilolang-runtime` check's build,
# which builds those apps in the same graph too (`--apps`), since a Rust dylib's symbols carry
# crate hashes and an app must come from the graph whose library it links. It reads none of the
# session's own crates, so an edit to the session never builds it again. A person who asks for a
# Rust app the collection lacks builds it with the runtime here.
thin_profile=thin-dev
thin_dir=
# The program a Rust app's package runs, as its manifest names it.
app_binary() {
    python3 -c 'import pathlib, sys, tomllib
print(pathlib.Path(tomllib.load(open(sys.argv[1], "rb"))["entrypoint"]["bin"]).name)' "apps/$1/tilo-app.toml"
}
# Whether the runtime build in $1 carries every asked-for Rust app's program.
carries_apps() {
    local app
    for app in "${rust_apps[@]}"; do [[ -f $1/$(app_binary "$app") ]] || return 1; done
}
build_thin() {
    if [[ -n ${TILO_TILOLANG_RUNTIME:-} ]]; then
        thin_dir=$TILO_TILOLANG_RUNTIME
    elif [[ -n $from_t ]]; then
        thin_dir=$(from_kept tilolang-runtime tilolang-runtime) \
            || thin_dir=$(from_check tilolang-runtime tilolang-runtime) || return 1
    fi
    if [[ -n $thin_dir ]] && carries_apps "$thin_dir"; then
        printf '%s\n' "$thin_dir" > "$target/nested-session.thin"
        return 0
    fi
    if [[ -n $in_t_job ]]; then
        echo "the tilolang runtime in ${thin_dir:-(none)} carries no build of ${rust_apps[*]}: the tilolang-runtime check builds the default collection's native apps (--apps)" >&2
        return 1
    fi
    if ((${#rust_apps[@]} == 0)); then
        bash dist/dev/tilolang-runtime-build.sh "$target/tilolang-runtime" || return 1
        printf '%s\n' "$target/tilolang-runtime" > "$target/nested-session.thin"
        return 0
    fi
    local packages
    packages="tilolang-process $(python3 tools/apps/app_release.py --apps "${rust_apps[*]}" | jq -r '.packages | join(" ")')"
    INCLUDE_PACKAGES=$(python3 tools/apps/app_release.py --collection default --native-packages | xargs) \
        BUILD_PACKAGES=$packages TARGET_DIR=$target PROFILE=$thin_profile \
        os/scripts/build-thin-apps.sh || return 1
    printf '%s\n' "$target/$thin_profile" > "$target/nested-session.thin"
}

# --- Main's kept builds ------------------------------------------------------------------------
# Main warms the session's checks (`t.toml`, `warm`) so a session that starts from a head main
# built opens in seconds; main moves faster than a warm run builds, so a checkout at its newest
# head is usually 20-40 commits past the newest head a warm run finished. Building the tree's own
# state there compiles everything above the crates main changed since (t.tilo.so, 2026-12-02: a
# fresh `cargo headless` took about an hour, nearly all of it the session's programs). Instead,
# the pieces come from the newest commit of main each check passed at, as t's board knows it: the
# same build with nothing to compile. A check with no passed head in the last `COVERAGE` commits,
# and a checkout without t, builds this tree's own as before.
COVERAGE=200
coverage_json=$target/nested-session.main-coverage.json
coverage_ready=
# The pieces taken from main's kept builds, as `<check> <commit>`: the session's start says them.
# Written from the pieces' subshells, so it is a file, not a variable.
warmed_file=$target/nested-session.warm-sources
# `t main --coverage`, read once for this build. Called before the pieces start, so they share it.
warm_heads() {
    [[ -n $from_t ]] || return 1
    if [[ -z $coverage_ready ]]; then
        coverage_ready=1
        local repo
        repo=$(basename "$(git remote get-url origin 2>/dev/null)" .git 2>/dev/null) || true
        [[ -n ${repo:-} ]] || repo=tilo
        t main --repo "$repo" --coverage=$COVERAGE --json > "$coverage_json" 2>/dev/null || return 1
    fi
    [[ -s $coverage_json ]]
}
# The newest commit of main `check` has a passing verdict at, from that coverage; nothing where
# the last `COVERAGE` commits have none for it.
warm_head() {
    warm_heads || return 1
    python3 - "$coverage_json" "$1" <<'PY'
import json, sys
try:
    commits = json.load(open(sys.argv[1])).get("commits", [])
except Exception:
    raise SystemExit(1)
for commit in commits:
    if commit.get("checks", {}).get(sys.argv[2]) is True:
        print(commit["sha"])
        raise SystemExit(0)
raise SystemExit(1)
PY
}
# A run of `check` at `head` whose answer is t's kept one: `t test --rev` asks at that commit and
# the cache answers, so the run it starts names the artifacts `t outputs --run` reads.
kept_run() {
    local head=$1 check=$2 run
    git cat-file -e "$head^{commit}" 2>/dev/null || git fetch --quiet origin "$head" 2>/dev/null || return 1
    run=$(t test --rev "$head" "$check" --detach --json 2>/dev/null \
        | python3 -c 'import json, sys
try: print(json.load(sys.stdin).get("run", ""))
except Exception: print("")' 2>/dev/null) || return 1
    [[ -n $run ]] || return 1
    printf '%s\n' "$run"
}
# `check`'s outputs as main's kept build of it: the newest head it passed at, that run's artifacts.
# A fetch that does not come in a couple of minutes is a head whose kept answer went (or a check
# that is really building): this tree's own build is asked instead.
from_kept() {
    local check=$1 dir=$2 head run
    head=$(warm_head "$check") || return 1
    run=$(kept_run "$head" "$check") || return 1
    echo "==> $check from main's build of ${head:0:10} ($run)" >&2
    if fetch_check "$check" "$dir" "$head" "${TILO_NESTED_KEPT_WAIT:-180}" --run "$run"; then
        printf '%s %s\n' "$check" "$head" >> "$warmed_file"
        return 0
    fi
    echo "==> $check: main's build of ${head:0:10} would not come; this tree's is built instead" >&2
    return 1
}

# A check's outputs from t into this checkout: its build's `dir` under target/session-parts.
#
# The account's kept copy is keyed by the commit whose build it is (this checkout's, or the commit
# of main a kept build was taken from), so a tree at a commit another already fetched takes its
# copy in seconds, and trees at different commits never fetch from one directory. t is asked into
# a directory of this build's own, seeded with hard links from the kept copy first, so it brings
# only the files that differ. Nothing waits on t while holding a lock: the lock is this checkout's
# own (`$check.lock` under its target, so two checkouts never wait on each other), held only while
# the files are placed and what t brought is added to the kept copy, with a bound on the wait. The
# checkout gets hard links to exactly the files t listed for this tree: the kept copy also holds
# earlier builds' files, and one a dirty tree left under the same commit is a head start only,
# since t checks every file it reuses by its hash.
from_check() { fetch_check "$1" "$2" "" ""; }
# `fetch_check CHECK DIR KEY LIMIT [t outputs options...]`: the outputs of CHECK's build for KEY
# (this checkout's commit when empty), placed under DIR in target/session-parts. LIMIT bounds the
# wait for t when set.
fetch_check() {
    local check=$1 dir=$2 key=$3 limit=$4 base cache seed listing stage found mine
    shift 4
    [[ -n $key ]] || key=$(git rev-parse --verify --quiet HEAD 2>/dev/null) \
        || key=tree-$(printf '%s' "$repo_root" | sha256sum | cut -c1-16)
    base=${XDG_CACHE_HOME:-$HOME/.cache}/tilo/session-parts
    cache=$base/$key/$check
    mine=$target/session-parts/$check
    mkdir -p "$base/$key" "$target/session-parts"
    stage=$(mktemp -d "$target/session-parts/$check.fetch.XXXXXX")
    listing=$stage.files
    echo "==> $check from t ($key)" >&2
    # Seeded with hard links from the kept copy: t then brings only what differs, writing each
    # file aside and moving it into place. A copy kept before the parts were keyed by commit
    # stands in until this key has one: t checks every file it reuses, so it is a head start,
    # not an answer, and it is left where the checkout running the older build still reads it.
    seed=$cache
    [[ -d $seed ]] || seed=$base/$check
    [[ -d $seed ]] && { cp -al "$seed"/. "$stage"/ 2>/dev/null || true; }
    # What t says it waits on goes to the person; the files it placed, one a line ("PATH" or
    # "PATH (unchanged)"), are this build's list: plain text, even where T_OUTPUT asks t for JSON.
    local bound=()
    [[ -n $limit ]] && command -v timeout >/dev/null && bound=(timeout "$limit")
    if ! "${bound[@]}" t outputs --human "$@" "$check" --to "$stage" > "$listing"; then
        rm -rf "$stage"
        rm -f "$listing"
        echo "t gave no $check; see \`t log $check\`" >&2
        return 1
    fi
    sed -i 's/ (unchanged)$//' "$listing"
    # The outputs' directory named `dir`, found below what t gave (whose own name may be the same).
    found=$(awk -v stage="$stage" -v dir="/$dir/" 'index($0, stage "/") == 1 {
        rest = substr($0, length(stage) + 1); at = index(rest, dir)
        if (at) { print stage substr(rest, 1, at + length(dir) - 2); exit } }' "$listing")
    if [[ -z $found || ! -d $found ]]; then
        rm -rf "$stage"
        rm -f "$listing"
        echo "no $dir in what t gave for $check ($stage)" >&2
        return 1
    fi
    awk -v dir="$found/" 'index($0, dir) == 1 { print substr($0, length(dir) + 1) }' "$listing" > "$listing.rel"
    # Placing this checkout's copy, and adding what t brought to the kept copy, is all that must
    # not happen twice in one checkout at once. Both are hard links, so the hold is brief.
    (
        if ! flock -n 8; then
            echo "==> waiting up to 5 minutes for another fetch of $check in this checkout" \
                 "($mine.lock)" >&2
            flock -w 300 8 || {
                echo "gave up: another fetch of $check held $mine.lock for 5 minutes" >&2
                exit 1
            }
        fi
        rm -rf "$mine"
        mkdir -p "$mine"
        (cd "$found" && xargs -d '\n' cp -l --parents -t "$mine" < "$listing.rel" 2>/dev/null) \
            || (cd "$found" && xargs -d '\n' cp -p --reflink=auto --parents -t "$mine" < "$listing.rel") \
            || exit 1
        # Each file t brought that the kept copy lacks or holds otherwise, linked in one at a
        # time and renamed into place: a checkout seeding from the copy sees whole files only.
        keep_copy "$stage" "$cache" || true
    ) 8>"$mine.lock" || { rm -rf "$stage"; rm -f "$listing" "$listing.rel"; return 1; }
    rm -rf "$stage"
    rm -f "$listing" "$listing.rel"
    printf '%s\n' "$mine"
}

# Add what `stage` holds that `cache` lacks or holds differently, each file aside and renamed.
keep_copy() {
    local stage=$1 cache=$2 f rel to
    while IFS= read -r -d '' f; do
        rel=${f#"$stage"/}
        to=$cache/$rel
        mkdir -p "${to%/*}"
        if [[ -L $f ]]; then
            [[ $(readlink "$f") == "$(readlink "$to" 2>/dev/null)" ]] && continue
            ln -sfn "$(readlink "$f")" "$to.fetch.$$" && mv -f "$to.fetch.$$" "$to" || true
        else
            [[ $f -ef $to ]] && continue
            { ln "$f" "$to.fetch.$$" 2>/dev/null || cp -p "$f" "$to.fetch.$$"; } \
                && mv -f "$to.fetch.$$" "$to" || true
        fi
    done < <(find "$stage" -mindepth 1 \( -type f -o -type l \) -print0)
}

# --- The env-runtime --------------------------------------------------------------------------
# Sealed with the dev key into the layout os/scripts/install-env-runtime.sh installs from, as a
# run's dev images get theirs (tools/ci/publish/env-runtime.sh dev): the session ships it in a
# system store of its own, and the ush supervisor finds it there as on a Tilo device.
env_runtime_dir=
seal_env_runtime() {
    if [[ -n ${TILO_ENV_RUNTIME:-} ]]; then
        env_runtime_dir=$TILO_ENV_RUNTIME
    elif [[ -n $from_t ]]; then
        env_runtime_dir=$(from_kept "env-runtime-dev-$arch" "dev/$arch") \
            || env_runtime_dir=$(from_check "env-runtime-dev-$arch" "dev/$arch") || return 1
    elif [[ -n ${TILO_ENV_RUNTIME_TREES:-} ]]; then
        local trees
        trees=$(realpath -m "$TILO_ENV_RUNTIME_TREES")
        [[ -f $trees/env-runtime-tree-$arch.tar && -f $trees/env-runtime-rpms-$arch.txt ]] \
            || { echo "no env-runtime tree for $arch in $trees" >&2; return 1; }
        env_runtime_dir=$target/nested-session-env-runtime
        rm -rf "$env_runtime_dir"
        # The packer (tilo-app-package) is the host build's: the host piece, where a need gave it.
        local packer_dir=$host_dir
        [[ -z $pieces_from ]] || packer_dir=$(piece_dir host)
        bash tools/ci/publish/env-runtime.sh dev "$arch" "$trees" "$packer_dir" "$env_runtime_dir" || return 1
    else
        echo 'the env-runtime comes from the env-runtime-dev check: run where t is at hand, or name the tree the image-env-runtime-dev-tree check published in TILO_ENV_RUNTIME_TREES' >&2
        return 1
    fi
    printf '%s\n' "$env_runtime_dir" > "$target/nested-session.env-runtime"
}

# --- The Chromium engine and the fonts ---------------------------------------------------------
# The Browser's Chromium engine (scripts/browser/build-host.py: the pinned CEF SDK and the native
# host), which the session signs as the `tilo-runtime/<RUNTIME_VERSION>` bundle Browser requires
# (ui::webview::chromium::runtime). The tilolang Browser (apps/tl/browser) pins that runtime, so
# the engine is there whenever the tree has that Browser. Its inputs are the CEF pin and the host's
# sources alone: the `chromium-engine` check builds it once for every tree. A developer's run
# without t builds it here, again only when the CEF pin or the host's sources change. The key
# hashes the sources themselves: a build copy of the tree (a builder's, synced without `.git`) has
# no index to list them from.
chromium_engine=$target/nested-session-chromium
chromium_dir=
build_chromium_engine() {
    if [[ -n ${TILO_CHROMIUM_ENGINE:-} ]]; then
        chromium_dir=$TILO_CHROMIUM_ENGINE/chromium
    elif [[ -n $from_t ]]; then
        chromium_dir=$(from_kept chromium-engine chromium-engine/chromium) \
            || chromium_dir=$(from_check chromium-engine chromium-engine/chromium) || return 1
    else
        local key began=$SECONDS
        key=$( { cat scripts/browser/cef-lock.json scripts/browser/build-host.py
                 find crates/engines/chromium-host/chromium crates/engines/chromium-blocker -type f -print \
                     | LC_ALL=C sort | xargs sha256sum; } \
               | sha256sum | cut -c1-64)
        if [[ ! -f $chromium_engine/.key || $(<"$chromium_engine/.key") != "$key" \
              || ! -x $chromium_engine/runtime/chromium/tilo-chromium-host ]]; then
            rm -rf "$chromium_engine"
            mkdir -p "$chromium_engine"
            python3 scripts/browser/build-host.py --runtime "$chromium_engine/runtime" \
                --jobs "${CARGO_BUILD_JOBS:-$(nproc)}" || return 1
            printf '%s\n' "$key" > "$chromium_engine/.key"
            printf 'built the Chromium engine in %s s\n' "$((SECONDS - began))"
        fi
        chromium_dir=$chromium_engine/runtime/chromium
    fi
    [[ -x $chromium_dir/tilo-chromium-host ]] || { echo "no Chromium engine in $chromium_dir" >&2; return 1; }
    printf '%s\n' "$chromium_dir" > "$target/nested-session.chromium"
}
# The product fonts: a session started from this build (an app walk's, in a VM that reaches
# nothing) sets its text in these and never fetches a font of its own, whichever pinned version
# the tree names. The `nested-session-fonts` check materializes them once for every tree.
fonts_dir=
prepare_fonts() {
    if [[ -n ${TILO_NESTED_FONTS:-} ]]; then
        fonts_dir=$TILO_NESTED_FONTS
    elif [[ -n $from_t ]]; then
        fonts_dir=$(from_kept nested-session-fonts nested-session-fonts) \
            || fonts_dir=$(from_check nested-session-fonts nested-session-fonts) || return 1
    else
        fonts_dir=$target/nested-session-fonts
        python3 tools/font-catalog.py prepare crates/ui/ui-core/assets/fonts "$fonts_dir" --scope fixtures || return 1
    fi
    printf '%s\n' "$fonts_dir" > "$target/nested-session.fonts"
}

# One program, built as the whole build builds it (its piece) and put in place in the build there
# is: a session started on that build runs the edit after its next start (`cargo headless swap`).
# Each file is written aside and moved in place, so a program running from the build, or the
# fetched copy it links to, is never written into. The build is then recorded as this tree's: the
# person who asked for this program said that is where the edit is.
if [[ -n $program ]]; then
    out=${out:-$target/nested-session}
    [[ -d $out/bin ]] || { echo "no session build in $out to put $program in: run \`cargo headless\` first" >&2; exit 1; }
    found= built=
    for name in "${pieces[@]}"; do
        declare -n files="${name}_files"
        for file in "${files[@]}"; do
            [[ ${file#*:} == "$program" ]] || continue
            found=$name
            built=$host_dir/${file%%:*}
        done
        unset -n files
    done
    if [[ -z $found ]]; then
        names=()
        for name in "${pieces[@]}"; do
            declare -n files="${name}_files"
            for file in "${files[@]}"; do names+=("${file#*:}"); done
            unset -n files
        done
        echo "$program is no program of the session's build: one of ${names[*]}" >&2
        echo "(an app's or the shared runtime's edit is the whole build's: \`cargo headless\` again)" >&2
        exit 1
    fi
    if [[ ${built#"$host_dir"/} == */* ]]; then
        build_piece "$found" 2>&1 | label "$found"
        [[ ${PIPESTATUS[0]} == 0 ]] || exit 1
        [[ -z $pieces_from ]] || built=$(piece_dir "$found")/$program
    else
        # The program alone: its piece's packages and features, so every unit is the
        # one the piece's build made, and only this binary is linked again, not its piece's others.
        # The profile is the piece's own: a `--config` that reshaped it (an unoptimised copy of the
        # program's package, say) keys the whole graph apart from the one main's checks keep, and a
        # one-line edit then recompiled every crate above it (t.tilo.so, 2026-12-02: a session swap
        # took 22 minutes at 1.4 cores where its piece's build was kept warm).
        declare -n args="${found}_build"
        one=() skip=0
        for arg in "${args[@]}"; do
            if ((skip)); then
                skip=0
                [[ $arg == "${built#"$host_dir"/}" ]] && one+=(--bin "$arg")
                continue
            fi
            if [[ $arg == --bin ]]; then skip=1; continue; fi
            one+=("$arg")
        done
        unset -n args
        if [[ -n $from_t ]]; then
            # On t the job runs in place in this session's own build there, which holds the
            # piece's units from its first such job on: only the program's package compiles
            # again. t lands the program in the checkout's own target directory.
            t cargo build --locked "${profile_args[@]}" "${one[@]}" 2>&1 | label "$found"
            [[ ${PIPESTATUS[0]} == 0 ]] || exit 1
            built=$repo_root/target/${host_dir##*/}/${built#"$host_dir"/}
        else
            cargo build --locked "${profile_args[@]}" "${one[@]}" 2>&1 | label "$found"
            [[ ${PIPESTATUS[0]} == 0 ]] || exit 1
            [[ -z $pieces_from ]] || built=$(piece_dir "$found")/$program
        fi
    fi
    for place in "$out/bin/$program" "$out/thin-app/$program"; do
        [[ -e $place ]] || continue
        cp -p "$built" "$place.swapping"
        mv -f "$place.swapping" "$place"
    done
    if [[ -s $out/.tilo-build-provenance.main ]]; then
        # The rest of the build is main's kept builds: this program joins their record, which
        # would otherwise be replaced by a digest claiming the whole session this tree's.
        grep -v "^$program " "$out/.tilo-build-provenance.main" > "$out/.tilo-build-provenance.main.swap" \
            && printf '%s this tree %s
' "$program" \
                 "$(git rev-parse --verify --quiet HEAD 2>/dev/null || printf 'unknown')" \
                 >> "$out/.tilo-build-provenance.main.swap" \
            && mv -f "$out/.tilo-build-provenance.main.swap" "$out/.tilo-build-provenance.main" \
            && cp -p "$out/.tilo-build-provenance.main" "$out/thin-app/.tilo-build-provenance.main"
    else
        "$repo_root/dist/dev/build-provenance.sh" write "$out" "$out/thin-app"
    fi
    echo "==> $program is in place in $out" >&2
    exit 0
fi

# --- Build the pieces side by side ------------------------------------------------------------
# Under t the pieces are separate asks, answered at once where t has them. Here the host build
# and the thin build share the machine through one jobserver.
mkdir -p "$target"
began=$SECONDS
if [[ -z $from_t ]]; then
    jobs=${CARGO_BUILD_JOBS:-$(nproc)}
    jobserver=$target/nested-session.jobserver
    rm -f "$jobserver"
    mkfifo "$jobserver"
    exec 9<>"$jobserver"
    # Each cargo keeps one implicit token; the fifo holds the rest.
    if (( jobs > 2 )); then head -c $((jobs - 2)) /dev/zero | tr '\0' + >&9; fi
    export MAKEFLAGS="-j$jobs --jobserver-auth=fifo:$jobserver"
fi
rm -f "$target"/nested-session.{thin,env-runtime,chromium,fonts} "$warmed_file"
# Which of main's heads each check passed at, read once here so the pieces share it: a checkout
# with t asks its kept builds first, and builds this tree's own only where main has none.
warm_heads || true
# The env-runtime sealed here needs the host build's packer, so without t it follows that build.
started=()
if [[ -n ${TILO_ENV_RUNTIME:-} || -n $from_t ]]; then
    (build_host) & started+=("$!" host)
    (seal_env_runtime 2>&1 | label env-runtime; exit "${PIPESTATUS[0]}") & started+=("$!" env-runtime)
else
    (build_host && { seal_env_runtime 2>&1 | label env-runtime; exit "${PIPESTATUS[0]}"; }) & started+=("$!" host-and-env-runtime)
fi
(build_thin 2>&1 | label thin; exit "${PIPESTATUS[0]}") & started+=("$!" thin)
(build_chromium_engine 2>&1 | label chromium; exit "${PIPESTATUS[0]}") & started+=("$!" chromium)
(prepare_fonts 2>&1 | label fonts; exit "${PIPESTATUS[0]}") & started+=("$!" fonts)
# The tree's translations, packed as the OS image packs them: every language a catalogue is
# translated into, one directory per language, beside the apps that read them. An app package
# carries its source language alone, so without these a session started from this build shows
# every app in English whatever language the session speaks.
language_packs=$target/nested-session-language-packs
rm -rf "$language_packs"
(python3 tools/apps/language_packs.py build . "$language_packs" 2>&1 | label languages; exit "${PIPESTATUS[0]}") & started+=("$!" languages)
failed=0
wait_pieces "${started[@]}" || failed=1
if [[ -z $from_t ]]; then
    exec 9<&-
    rm -f "$jobserver"
    unset MAKEFLAGS
fi
(( failed == 0 )) || { echo "the nested-session build failed: ${failed_pieces[*]}" >&2; exit 1; }
printf 'built the pieces in %s s\n' "$((SECONDS - began))" >&2
thin_dir=$(<"$target/nested-session.thin")
env_runtime_dir=$(<"$target/nested-session.env-runtime")
chromium_dir=$(<"$target/nested-session.chromium")
fonts_dir=$(<"$target/nested-session.fonts")
rm -f "$target"/nested-session.{thin,env-runtime,chromium,fonts}

# --- Assemble -------------------------------------------------------------------------------------
# Hard links where the piece is on this file system: no bytes copied, and the next build
# replaces a file rather than writing into it, so what a running session reads stays as it was.
place() { cp -al "$@" 2>/dev/null || cp -a "$@"; }
place_dir() { cp -al "$1" "$2" 2>/dev/null || { rm -rf "$2"; cp -a "$1" "$2"; }; }
rm -rf "$out"
mkdir -p "$out/bin" "$out/thin-app"
for name in "${pieces[@]}"; do
    if [[ -n $pieces_from ]]; then
        place "$(piece_dir "$name")"/* "$out/bin/"
    else
        declare -n files="${name}_files"
        for file in "${files[@]}"; do place "$host_dir/${file%%:*}" "$out/bin/${file#*:}"; done
        unset -n files
    fi
done
place "$thin_dir/libruntime_dylib.so" "$thin_dir/runtime-engines" "$thin_dir/tilolang-process" "$out/thin-app/"
while IFS= read -r engine; do place "$thin_dir/$engine" "$out/thin-app/"; done < "$thin_dir/runtime-engines"
for app in "${rust_apps[@]}"; do place "$thin_dir/$(app_binary "$app")" "$out/thin-app/"; done
# The runtime bundle carries the exact libstd the runtime links, so the session needs no local
# Rust toolchain: the thin build's own, beside it, or this toolchain's for a build made here.
needed_std=$(readelf -dW "$out/thin-app/libruntime_dylib.so" \
    | sed -n 's/.*Shared library: \[\(libstd-[^]]*\)\].*/\1/p')
[[ -n $needed_std ]] || { echo "libruntime_dylib.so links no libstd" >&2; exit 1; }
if [[ -f $thin_dir/$needed_std ]]; then
    place "$thin_dir/$needed_std" "$out/thin-app/"
else
    cp -p "$(rustc --print target-libdir)/$needed_std" "$out/thin-app/"
fi
place_dir "$env_runtime_dir" "$out/env-runtime"
place_dir "$chromium_dir" "$out/chromium-engine"
# The engine's files hashed once, here: every session signs the engine runtime it runs, and a
# session that hashed this tree on each start spent seconds of a person's start doing it.
( cd "$out/chromium-engine" && find . -type f -print0 | LC_ALL=C sort -z | xargs -0 sha256sum ) \
    | sha256sum | cut -c1-64 > "$out/chromium-engine.sha256"
place_dir "$fonts_dir" "$out/fonts"
place_dir "$language_packs" "$out/language-packs"
# The session's private D-Bus: Tilo OS hosts run their user bus on dbus-broker and carry no
# dbus-daemon, which the nested session starts one of per session (dist/dev/session-bus.sh).
# nested-session-bus carries the build environment's (the build image's, the same Fedora
# release's, linking only libraries every Tilo host has) inside a cargo-built executable, so it
# comes back with the other programs from a build on another machine. A build environment
# without one builds it empty, and it refuses to run. Checked where it was built: a build that came
# from t carries the build image's, which runs on a Tilo host and not necessarily on the machine
# that fetched it (a builder's container with an older libdbus), and t's own `nested-session`
# check makes this check in that image.
if [[ -z $from_t ]]; then
    "$out/bin/nested-session-bus" --version >/dev/null \
        || { echo "nested-session-bus carries no working dbus-daemon: build where dbus-daemon is installed" >&2; exit 1; }
fi
printf 'staged the nested session in %s (%s s)\n' "$out" "$((SECONDS - began))"
# Which tree made this build: a run that uses it without rebuilding checks this record before
# it starts, so another tree's build is refused by name rather than run as this tree's code
# (dist/dev/build-provenance.sh). The staged session directory and its `thin-app` are recorded.
#
# In a t job nothing is recorded: the check's key, every file its job read, says which tree made
# it, and the record's digest is a hash of every file of the tree, which would make each of them
# one of the build's inputs. Whoever takes the build from t records it then.
if [[ -z $in_t_job ]]; then
    if [[ -s $warmed_file ]]; then
        # Programs from main's kept builds, not this tree's: a record of the tree's digest would
        # claim a build this tree never made. The session says instead which of main's commits
        # each piece came from, and `swap NAME` builds one from this tree.
        LC_ALL=C sort -u "$warmed_file" > "$out/.tilo-build-provenance.main"
        cp -p "$out/.tilo-build-provenance.main" "$out/thin-app/.tilo-build-provenance.main"
        rm -f "$out/.tilo-build-provenance" "$out/.tilo-build-provenance.files" \
              "$out/thin-app/.tilo-build-provenance" "$out/thin-app/.tilo-build-provenance.files"
    else
        "$repo_root/dist/dev/build-provenance.sh" write "$out" "$out/thin-app"
    fi
    rm -f "$warmed_file"
fi
