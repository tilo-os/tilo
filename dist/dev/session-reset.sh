# Sourced by `dist/dev/nested-session.sh` with `--reset-identity`: what the old person's session
# kept below its state directory goes with them; the package stores, logs and fonts are the
# session's and stay.

# `discard_person_in STATE [MOUNTINFO]`: check every path below STATE, then remove it: a refusal
# leaves the state as it was, and a process or mount of the state refuses the reset.
discard_person_in() {
    local state pattern path parent mountinfo live status lock lockfd held nullglob=0
    local -a doomed=() mounts=()
    state=$(realpath -m -- "$1")
    shopt -q nullglob && nullglob=1
    shopt -s nullglob
    for pattern in \
        config/tilo/accounts \
        config/tilo/identity \
        identity \
        secrets \
        home/.local/state/tilo/runtime \
        'config/tilo/state.json' \
        'config/tilo/state.json.*' \
        'config/tilo/state.owner.json' \
        'config/tilo/state.automerge*' \
        state/tilo/device \
        state/tilo/files \
        state/tilo/cloud \
        data/tilo-browser \
        data/tilo-workspaces
    do
        for path in "$state"/$pattern; do
            parent=$(realpath -m -- "$(dirname -- "$path")")
            case $parent in
                "$state"|"$state"/*) ;;
                *)
                    echo "session-reset: refusing to remove $path, outside $state" >&2
                    ((nullglob)) || shopt -u nullglob
                    return 1 ;;
            esac
            doomed+=("$parent/$(basename -- "$path")")
        done
    done
    ((nullglob)) || shopt -u nullglob
    # `fs` and the session are dumpable, so their environ names the state; the device daemon is
    # not, and its own lock on the place says that it runs.
    status=0
    live=$(grep -laF -- "TILO_IDENTITY_ROOT=$state/identity" /proc/[0-9]*/environ 2>/dev/null) || status=$?
    live=${live%%$'\n'*}
    if [[ -n $live ]]; then
        echo "session-reset: refusing: a process of this state is still running (${live%/environ})" >&2
        return 1
    fi
    if [[ $status -gt 2 ]]; then
        echo "session-reset: refusing: could not scan processes (grep exit $status)" >&2
        return 1
    fi
    mountinfo=${2:-/proc/self/mountinfo}
    if ! [[ -r $mountinfo ]]; then
        echo "session-reset: refusing: cannot read $mountinfo" >&2
        return 1
    fi
    while read -r _ _ _ _ target rest; do
        [[ -n $target ]] || continue
        target=${target//\\040/ }
        target=${target//\\011/$'\t'}
        target=${target//\\012/$'\n'}
        target=${target//\\134/\\}
        mounts+=("$target")
    done < "$mountinfo"
    for path in "${doomed[@]}"; do
        for target in ${mounts[@]+"${mounts[@]}"}; do
            if [[ $target == "$path" || $target == "$path"/* ]]; then
                echo "session-reset: refusing to remove $path: $target is mounted" >&2
                return 1
            fi
        done
    done
    # The device daemon's own lock (`DaemonPlace::lock`), held for as long as it serves: it is
    # seen even when the daemon's key is gone, and holding it keeps a daemon from starting while
    # the store is removed.
    lock=$state/state/tilo/device/holder.lock
    if [[ -e $lock ]]; then
        command -v flock >/dev/null \
            || { echo "session-reset: refusing: flock is needed to check this device's daemon" >&2; return 1; }
        exec {lockfd}<"$lock" \
            || { echo "session-reset: refusing: cannot open $lock" >&2; return 1; }
        if ! flock -n "$lockfd"; then
            held=$(head -c 32 "$lock" 2>/dev/null | tr -d -c '0-9')
            exec {lockfd}<&-
            echo "session-reset: refusing: this device's daemon still holds $lock${held:+ (pid $held)}" >&2
            return 1
        fi
    fi
    rm -rf --one-file-system -- "${doomed[@]}"
    [[ -z ${lockfd:-} ]] || exec {lockfd}<&-
}
