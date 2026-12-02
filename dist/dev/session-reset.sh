# Sourced by `dist/dev/nested-session.sh` with `--reset-identity`: the old person's trees below
# the state directory go; the package stores, logs and fonts are the session's and stay.

# `discard_person_in STATE [MOUNTINFO]`: check every path below STATE, then remove it.
discard_person_in() {
    local state pattern path parent mountinfo live status device lock lockfd held nullglob=0
    local -a doomed=() mounts=()
    # Bytes, not characters: under a UTF-8 locale `read` can merge mountinfo fields.
    local LC_ALL=C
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
        printf -v target %b "${target//\\/\\0}"; mounts+=("$target")
    done < "$mountinfo"
    for path in "${doomed[@]}"; do
        for target in ${mounts[@]+"${mounts[@]}"}; do
            if [[ $target == "$path" || $target == "$path"/* ]]; then
                echo "session-reset: refusing to remove $path: $target is mounted" >&2
                return 1
            fi
        done
    done
    # The device daemon's own lock (`DaemonPlace::lock`): made here when absent, so two starts
    # of a brand-new state meet on one inode, and held while the store goes. A link there is
    # never written through: the daemon refuses one too.
    device=$state/state/tilo/device
    lock=$device/holder.lock
    if [[ -L $device || -L $lock ]]; then
        echo "session-reset: refusing: $lock is a link" >&2
        return 1
    fi
    command -v flock >/dev/null \
        || { echo "session-reset: refusing: flock is needed to check this device's daemon" >&2; return 1; }
    (umask 077; mkdir -p -- "$(dirname -- "$lock")" && : >>"$lock") \
        || { echo "session-reset: refusing: cannot make the device's lock" >&2; return 1; }
    exec {lockfd}<"$lock" \
        || { echo "session-reset: refusing: cannot open $lock" >&2; return 1; }
    status=0
    flock -n "$lockfd" || status=$?
    if [[ $status -ne 0 ]]; then
        exec {lockfd}<&-
        [[ $status -ne 1 ]] \
            && { echo "session-reset: refusing: could not check $lock (flock exit $status)" >&2; return 1; }
        held=$(head -c 32 "$lock" 2>/dev/null | tr -d -c '0-9')
        echo "session-reset: refusing: this device's daemon still holds $lock${held:+ (pid $held)}" >&2
        return 1
    fi
    status=0
    rm -rf --one-file-system -- "${doomed[@]}" || status=$?
    exec {lockfd}<&-
    if [[ $status -ne 0 ]]; then
        echo "session-reset: refusing: some of the person's trees could not be removed" >&2
        return 1
    fi
}
