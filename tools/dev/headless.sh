#!/usr/bin/env bash
# `cargo headless` kept running on a build server, and the loops that act on it: an edit to a
# tilolang app or a program reaches the running session in seconds, one step of an app's walk is
# walked against it in seconds, and `tilolang check` runs a binary the build server keeps.
#
#   tools/dev/headless.sh up [--apps "notes ..."] [cargo headless options]
#   tools/dev/headless.sh swap NAME            an app under apps/tl or a package by its path
#                                              (examples/rust-tally), or a program of the session
#   tools/dev/headless.sh step WALK [STEP ...] steps of app-walks/WALK.json, shots and walk.json
#   tools/dev/headless.sh tilolang ARGS ...    the session build's tilolang (check, fmt, describe)
#   tools/dev/headless.sh control ARGS ...     tilo-control in the session (windows, click, type)
#   tools/dev/headless.sh shot FILE            a PNG of the session's screen, brought here
#   tools/dev/headless.sh status | log | down
#
# `up --reset-identity` starts a new person in a fresh workspace; apps installed in the state
# stay and `--apps` adds to them. `dist/dev/nested-session.sh --help` says the rest.
# TILO_DEV_EXEC is the command that runs a program in this checkout's copy on the build server,
# in the same container and target directory every call (a cargo drop-in's `exec`, given as a
# prefix such as `my-exec --`); each call sees the checkout as it is now. Unset, everything runs
# here, for a checkout that is itself on the build server. The session's state is the server's
# target/headless; what a call brings back lands under this checkout's target/.
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)
cd "$repo_root"
read -r -a remote <<< "${TILO_DEV_EXEC:-}"
# `t exec` is not such a command: each call builds first, starts on a copy of the build its session
# kept and drops what it wrote there, and ends its program when the call ends, so the pieces moved
# to the server never stay and the session never stays up. A build server runs this itself.
if [[ ${remote[0]:-} == t || ${remote[0]:-} == */t ]] && [[ ${remote[1]:-} == exec ]]; then
    echo "headless.sh: TILO_DEV_EXEC=\"${TILO_DEV_EXEC}\" keeps neither the session nor its target" \
         "between calls; on the build server, run this with TILO_DEV_EXEC unset" >&2
    exit 2
fi
state=target/headless
build=target/nested-session
began=${EPOCHREALTIME/[.,]/}

there() { "${remote[@]}" "$@"; }
took() { printf '==> %s in %d ms\n' "$1" $(( (${EPOCHREALTIME/[.,]/} - began) / 1000 )) >&2; }
usage() { sed -n '2,/^set -euo/{/^set -euo/d;s/^# \{0,1\}//;p}' "$0"; }

# The session build's pieces no edit to the tree's crates changes (the env-runtime Terminal's
# environments start from, the Browser's engine and the fonts) come from t's checks where t is at
# hand here and the session runs elsewhere: fetched here, and copied to the server only when they
# differ from the copy it holds. A build server with t of its own fetches them itself.
pieces() {
    ((${#remote[@]})) && command -v t >/dev/null || return 0
    local check dir env cache key held
    # What the server holds of each piece, asked once.
    held=$(there bash -c 'cd target/dev-pieces 2>/dev/null && for key in *.key; do
        [[ -f $key ]] && printf "%s %s\n" "${key%.key}" "$(<"$key")"; done' || true)
    for spec in env-runtime-dev-$(uname -m):publish/env-runtime/dev/$(uname -m):TILO_ENV_RUNTIME \
                chromium-engine:chromium-engine:TILO_CHROMIUM_ENGINE \
                nested-session-fonts:nested-session-fonts:TILO_NESTED_FONTS; do
        IFS=: read -r check dir env <<< "$spec"
        cache=${XDG_CACHE_HOME:-$HOME/.cache}/tilo/session-parts/$check
        mkdir -p "$cache"
        if ! t outputs "$check" --to "$cache" > /dev/null || [[ ! -d $cache/target/$dir ]]; then
            # A piece t cannot give now is the one the server holds, while it holds one.
            grep -q "^$check " <<< "$held" || { echo "t gave no $check, and the build server holds none" >&2; return 1; }
            echo "==> t gave no $check: the build server's copy it holds stands" >&2
            piece_env+=("$env=target/dev-pieces/$check")
            continue
        fi
        key=$(cd "$cache/target/$dir" && find . -type f -printf '%P %s %T@\n' | LC_ALL=C sort | sha256sum | cut -c1-64)
        if ! grep -qx "$check $key" <<< "$held"; then
            # The call carries the checkout, not its input: the piece rides along as an untracked
            # directory of it for one call, moved into the server's target there and gone here.
            echo "==> copying $check to the build server" >&2
            mkdir -p "$carried"
            cp -al "$cache/target/$dir" "$carried/$check" 2>/dev/null || cp -a "$cache/target/$dir" "$carried/$check"
            moves+=("$check" "$key")
        fi
        piece_env+=("$env=target/dev-pieces/$check")
    done
    ((${#moves[@]})) || return 0
    local status=0
    there bash -c 'from=$1; shift; mkdir -p target/dev-pieces
        while (($#)); do
            rm -rf "target/dev-pieces/$1" && mv "$from/$1" "target/dev-pieces/$1" \
                && printf "%s\n" "$2" > "target/dev-pieces/$1.key" || exit 1
            shift 2
        done
        rm -rf "$from"' _ "$carried" "${moves[@]}" || status=$?
    rm -rf "$carried"
    return "$status"
}
carried=.headless-pieces
moves=()

command=${1:-help}
shift || true
case $command in
    up)
        piece_env=()
        pieces
        # The runner (`cargo headless`) outlives this call: it is the session's, in a session of
        # its own, and ends the session when it ends (`down`).
        there env "${piece_env[@]}" bash -c '
            state=$1; shift
            mkdir -p "$state"
            for piece in TILO_ENV_RUNTIME TILO_CHROMIUM_ENGINE TILO_NESTED_FONTS; do
                [[ -z ${!piece:-} || ${!piece} == /* ]] || export "$piece=$PWD/${!piece}"
            done
            if [[ -f $state/runner.pid ]] && kill -0 "$(<"$state/runner.pid")" 2>/dev/null; then
                echo "a session is already up (tools/dev/headless.sh down stops it)" >&2; exit 1
            fi
            bin=${CARGO_TARGET_DIR:-target}/debug/tilo-local
            if [[ ! -x $bin ]] || [[ -n $(find tools/tilo-local crates/platform/tilo-socket crates/platform/advisory-lock -type f -newer "$bin" -print -quit 2>/dev/null) ]]; then
                cargo build --locked --quiet --package tilo-local >&2 || exit 1
            fi
            rm -f "$state/ready.json"
            setsid "$bin" headless --state "$state" "$@" > "$state/runner.log" 2>&1 < /dev/null &
            echo $! > "$state/runner.pid"
            # What the build and start say as they go, not only once the session answers: a cold
            # build takes minutes, and a caller shown nothing cannot tell it from a hang.
            echo "==> building the session and starting it ($state/runner.log follows)" >&2
            # Every `t` run of the build says its id as it starts, in the file and here; say how
            # to follow one, so a wait names the run to look at.
            echo "==> each t run of the build is named \"t: run <id>\"; follow one with \"t follow <id>\"" >&2
            seen=0
            until [[ -f $state/ready.json ]]; do
                kill -0 "$(<"$state/runner.pid")" 2>/dev/null \
                    || { tail -40 "$state/runner.log" >&2
                         # A build that failed earlier than its last lines still names itself.
                         grep -E "failed with exit status|^[a-z0-9_-]+: error" "$state/runner.log" | tail -20 >&2
                         echo "the session ended before it answered (all of it: $state/runner.log)" >&2; exit 1; }
                if [[ -s $state/runner.log ]]; then
                    tail -c +$((seen + 1)) "$state/runner.log" >&2
                    seen=$(wc -c < "$state/runner.log")
                fi
                sleep 1
            done
            [[ ! -s $state/runner.log ]] || tail -c +$((seen + 1)) "$state/runner.log" >&2' _ "$state" "$@"
        took "the session is up"
        ;;
    swap)
        there bash -c '
            state=$1; shift
            bin=${CARGO_TARGET_DIR:-target}/debug/tilo-local
            if [[ ! -x $bin ]] || [[ -n $(find tools/tilo-local crates/platform/tilo-socket crates/platform/advisory-lock -type f -newer "$bin" -print -quit 2>/dev/null) ]]; then
                cargo build --locked --quiet --package tilo-local >&2 || exit 1
            fi
            exec "$bin" headless swap --state "$state" "$@"
        ' _ "$state" "$@"
        took "swapped $*"
        ;;
    step)
        walk=${1:?tools/dev/headless.sh step WALK [STEP ...]}
        shift
        steps=()
        for step in "$@"; do steps+=(--step "$step"); done
        out=target/headless-walk/$walk
        rm -rf "$out"
        mkdir -p "$out"
        # The walk's report goes to stderr; what it wrote comes back as the call's output.
        set +e
        there bash -c 'out=$1; shift; rm -rf "$out"; mkdir -p "$out"
            python3 scripts/headless-examples/app-walk.py "$@" --out "$out" >&2; status=$?
            tar -C "$out" -c . | base64 -w0; exit $status' _ \
            "$out" "$walk" --session "$state" "${steps[@]}" | base64 -d -i | tar -x -C "$out"
        status=${PIPESTATUS[0]}
        set -e
        echo "==> $out/walk.json, shots in $out/shots" >&2
        took "walked ${*:-every step of $walk}"
        exit "$status"
        ;;
    tilolang)
        # The session build's own CLI build: reuse the staged binary directly when no Rust crate
        # source is newer, avoiding a cargo/t round-trip while iterating on .tl apps.
        # What it writes in the tree (`check --write-ids`' app.ids, `fmt`, `describe --write`) comes
        # back here: the files newer than the run's start, as the call's output; its words go to
        # stderr.
        set +e
        there bash -c '
            bin=
            for cand in target/nested-session/bin/tilolang target/lounge-local/tilolang; do
                if [[ -x $cand ]] && [[ -z $(find crates Cargo.lock -type f -newer "$cand" -print -quit 2>/dev/null) ]]; then
                    bin=$cand
                    break
                fi
            done
            if [[ -z $bin ]]; then
                # Built as the `session-cli` piece builds it, the check main warms: a feature set
                # of its own (`--no-default-features` here before) is a build no check keeps, so t
                # compiled the whole graph again on every call, minutes for a check of a .tl app.
                cargo build --locked --quiet $(bash dist/dev/nested-session-build.sh --builds | grep -- "--bin tilolang ") >&2 \
                    || exit 1
                bin=target/lounge-local/tilolang
            fi
            mark=$(mktemp -p target); "$bin" "$@" >&2; status=$?
            find . \( -path ./target -o -path ./.git \) -prune -o -type f -newer "$mark" -print0 \
                | tar -c --null -T - | base64 -w0
            rm -f "$mark"; exit $status' _ "$@" | base64 -d -i | tar -x -v
        status=${PIPESTATUS[0]}
        set -e
        took "tilolang $*"
        exit "$status"
        ;;
    control)
        there "$build/bin/tilo-control" "$@"
        ;;
    shot)
        file=${1:?tools/dev/headless.sh shot FILE}
        there bash -c '"$1" screenshot target/headless-shot.png >&2 && base64 -w0 target/headless-shot.png' _ \
            "$build/bin/tilo-control" | base64 -d -i > "$file"
        took "shot $file"
        ;;
    status)
        there bash -c 'state=$1
            if [[ -f $state/runner.pid ]] && kill -0 "$(<"$state/runner.pid")" 2>/dev/null && [[ -f $state/ready.json ]]; then
                cat "$state/ready.json"
            else
                echo "no session is up (tools/dev/headless.sh up)" >&2; exit 1
            fi' _ "$state"
        ;;
    log)
        there tail -n "${1:-60}" "$state/logs/session.log"
        ;;
    down)
        there bash -c 'state=$1
            [[ -f $state/runner.pid ]] || exit 0
            pid=$(<"$state/runner.pid")
            kill -TERM "$pid" 2>/dev/null || true
            while kill -0 "$pid" 2>/dev/null; do sleep 0.2; done
            rm -f "$state/runner.pid" "$state/ready.json"' _ "$state"
        took "the session is down"
        ;;
    help | -h | --help) usage ;;
    *) echo "no command $command (tools/dev/headless.sh help)" >&2; exit 2 ;;
esac
