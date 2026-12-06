#!/usr/bin/env bash
# Walk one part of a person's first hour in every version its step file names that is still in
# the tree — the Rust shell and the tilolang one, a Rust app and its port — on the session build
# TILO_NESTED_SESSION_BUILD names, which this never builds (dist/dev/nested-session-build.sh). One
# step file per walk says what a person does (scripts/headless-examples/app-walks/); the walk is
# scripts/headless-examples/app-walk.py. Where the walk has a baseline from main
# (app-walks/baseline/WALK.json), what it found is held to it, and a regression fails.
#
#   tools/ci/app-walk.sh OUT WALK|FAMILY [app-walk.py args...]
#
# T_INPUT_ONLY (rust|tl) walks one version, T_INPUT_DISCOVER=1 keeps every step's controls,
# T_INPUT_WALK one walk of the family, T_TESTS the steps a `t test ... --test STEP` run names
# (one per line): the walk still starts its session and prepares what its steps need, then walks
# only those, in the walk's order and with their whole patience.
#
# OUT gets the walk's page (walk.md), what it found (walk.json, summary.json), the comparison
# (compare.md, compare.json), every snapshot and each session's log — what the `app-walk/WALK`
# check keeps. Each version's session state is
# temporary: it is the sessions' installed apps, not what a person reads the walk by.
set -euo pipefail
# A command that fails under `set -e` exits before the walk says anything — the seat's, the
# wrapper's, a step's — and a walk that fails without a word keeps no evidence and names no
# cause. `set -E` carries the report into the functions and subshells that fail; the exit hook
# prints it, outside whatever redirection the failing command had.
set -E
stopped_at=
trap 'stopped_at="${FUNCNAME[0]:-the script} at ${BASH_SOURCE:-?}:${LINENO}: $BASH_COMMAND"' ERR

# Every line the walk says is stamped with the seconds since the job began, so a slow walk says
# where its time went: the seat, the packages it builds, the session's start, each step.
began=${EPOCHREALTIME/[.,]/}
stamped() {
    local line
    while IFS= read -r line; do
        printf '[%4ds] %s\n' $(( (${EPOCHREALTIME/[.,]/} - began) / 1000000 )) "$line"
    done
}

out=${1:?usage: $0 OUT_DIR APP [args...]}
app=${2:?usage: $0 OUT_DIR APP [args...]}
shift 2
repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)
cd "$repo_root"

target=$(realpath -m "${CARGO_TARGET_DIR:-target}")
build=$(realpath -m "${TILO_NESTED_SESSION_BUILD:-$target/nested-session}")
[[ -x $build/bin/tilo-session ]] || {
    echo "no session build in $build (dist/dev/nested-session-build.sh)" >&2
    exit 1
}
export TILO_NESTED_SESSION_BUILD=$build
# Every app the walks open writes its own startup timeline, and the session's log carries each
# open's phases (the launcher's, the sandbox's, loading, fonts, records, the first tree) as
# `APP-STARTUP`: an open that is over the bar says where its time went.
export TILO_STARTUP_TIMELINE=1
# The walks are scripts, not modules: nothing may drop bytecode into the tree.
export PYTHONDONTWRITEBYTECODE=1

# The walk's session runs on the seat a device gives a person (tools/ci/seat.sh).
# shellcheck source=tools/ci/seat.sh
source "$repo_root/tools/ci/seat.sh"
seat_up
echo "app-walk: the seat is up" | stamped >&2

out=$(realpath -m "$out")
# The walk's scratch, on a tree the session account can read all the way up:
# the job's own temporary directory belongs to this caller alone (0700), and an
# app's state is synced to every directory above it, so a session's state under
# it fails to be written (the shell runtime's environment record, an app's
# records). A person's state lives under their home, readable by them.
base=$(mktemp -d -p /var/tmp tilo-app-walk.XXXXXXXX)
chmod 0755 "$base"
run=$base/run
states=$base/states
mkdir -m 0755 "$run" "$states"
rm -rf -- "$out"
mkdir -p -- "$out"
# What a person reads a walk by: its page, its verdict, the snapshots and the logs.
keep() {
    seat_down
    local from=$run/walk
    [[ -d $from ]] || from=$run
    (cd "$from" && find . -maxdepth 6 -type f \
        \( -name '*.json' -o -name '*.png' -o -name '*.log' -o -name '*.md' \) \
        -size -20M -exec cp --parents -t "$out" {} +)
    echo "app-walk: kept $(find "$out" -name '*.png' | wc -l) of $(find "$from" -name '*.png' | wc -l) snapshots" >&2
    # Each session's own logs say what an app did, and why one did not open: the walk's logs
    # are only the launcher's word for the session, which ends with it. Each keeps its own name
    # (state-tl-session.log, state-tl-pipewire.log): the session's and its sound's are apart.
    local log
    for log in "$states"/*/logs/*.log; do
        [[ -f $log ]] || continue
        cp "$log" "$out/$(basename "$(dirname "$(dirname "$log")")")-$(basename "$log")"
    done
    # A crash report says why an app stopped: it is the proof a walk that saw one needs.
    local state report
    for report in "$states"/*/cache/tilo/crashes/*; do
        [[ -f $report ]] || continue
        state=$(basename "$(dirname "$(dirname "$(dirname "$(dirname "$report")")")")")
        cp "$report" "$out/crashes-$state-$(basename "$report")"
    done
    rm -rf -- "$base"
}
# What a walk that stopped short says: where, before the seat's own logs are collected.
trap 'status=$?; if ((status)) && [[ -n ${stopped_at:-} ]]; then printf "app-walk: stopped with status %d: %s\n" "$status" "$stopped_at" >&2; fi; keep' EXIT

args=()
[[ -n ${T_INPUT_ONLY:-} ]] && args+=(--only "$T_INPUT_ONLY")
[[ -n ${T_INPUT_DISCOVER:-} ]] && args+=(--discover)
# T_INPUT_WALK walks one of a family's walks alone, by its step file's name (`gallery` of the
# apps family): what a run proving one app needs, without the family's others before it.
[[ -n ${T_INPUT_WALK:-} ]] && args+=(--only-walk "$T_INPUT_WALK")
# `t test app-walk/apps/files --test video` hands the steps it names in T_TESTS, one per line.
# The walk walks its setup and those steps, each with its whole patience: no step of the walk
# failed before them to cut it. A name no step has fails before the session starts, saying which
# steps the walk has.
if [[ -n ${T_TESTS:-} ]]; then
    while IFS= read -r step; do
        if [[ -n $step ]]; then
            args+=(--step "$step")
        fi
    done <<< "$T_TESTS"
fi
# Each walk is held to its baseline from main where it has one: an ordinary walk only on what
# it found (a step that did not walk, a control that went), the timed check (`--timed`) also on
# the work the guarded steps' apps did.
args+=(--compare)
python3 scripts/headless-examples/app-walk.py "$app" --out "$run/walk" --state "$states" \
    ${args[@]+"${args[@]}"} "$@" 2> >(stamped >&2)
