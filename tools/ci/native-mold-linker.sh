#!/usr/bin/env bash
# Default Rust linker for native GNU/Linux builds in the CI builder image.
# os/Containerfile.builder routes only the native target here and sets
# TILO_CI_MOLD_TARGET through Cargo's [env], so a cross build never reaches it.
set -euo pipefail

fail() {
    printf 'tilo-ci-mold: %s\n' "$*" >&2
    exit 2
}

[[ $(uname -s) == Linux ]] || fail 'requires Linux'
case "$(uname -m)" in
    aarch64) native_arch=aarch64 ;;
    x86_64) native_arch=x86_64 ;;
    *) fail 'unsupported native architecture' ;;
esac

[[ ${TILO_CI_MOLD_TARGET:-} == "$native_arch-unknown-linux-gnu" ]] ||
    fail 'TILO_CI_MOLD_TARGET must match the native GNU Rust target'

threads=${TILO_CI_MOLD_THREADS:-2}
[[ $threads =~ ^[1-9][0-9]?$ && $threads -le 32 ]] ||
    fail 'TILO_CI_MOLD_THREADS must be between 1 and 32'

command -v mold >/dev/null || fail 'mold is missing from the builder'
command -v gcc >/dev/null || fail 'gcc is missing from the builder'
case "$(gcc -dumpmachine)" in
    "$native_arch"-*-linux-gnu|"$native_arch"-linux-gnu|"$native_arch"-redhat-linux) ;;
    *) fail 'gcc is not a matching native GNU/Linux driver' ;;
esac

# Preserve every object, library, and hardening argument supplied by rustc.
# The final linker selection wins over any default injected by the driver.
#
# --no-fork: by default mold links in a child process and its parent waits for
# it. Where that child dies without a word, the parent exits 1 and gcc, seeing
# an ordinary exit, adds nothing either: links of tilolang-process's test
# binaries and tilo-session's on t's ci-x86-2 node failed 14 times in a day as
# a bare "linking with tilo-ci-mold failed: exit status: 1". Run in gcc's own
# child, a signal that ends mold is reported by gcc ("ld terminated with
# signal N").
oom_kills() {
    local events
    events=/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup 2>/dev/null)/memory.events
    sed -n 's/^oom_kill //p' "$events" 2>/dev/null || true
}
kills_before=$(oom_kills)
status=0
gcc "$@" -fuse-ld=mold "-Wl,--threads=$threads" -Wl,--no-fork || status=$?
((status == 0)) && exit 0

# A failed link says what this script can see of why, beside what gcc and mold
# said: memory killed in this cgroup during the link, and the room left where
# the output is written (mold maps its output, so a full disk or quota ends it
# with SIGBUS rather than a message).
output=a.out
previous=
for arg in "$@"; do
    [[ $previous == -o ]] && output=$arg
    previous=$arg
done
kills_after=$(oom_kills)
said="exit status $status"
((status > 128)) && said="killed by signal $((status - 128)) ($(kill -l $((status - 128)) 2>/dev/null || echo '?'))"
memory="no memory kill in its cgroup"
if [[ -n $kills_after && ${kills_after:-0} -gt ${kills_before:-0} ]]; then
    memory="its cgroup killed $((kills_after - kills_before)) process(es) for memory during the link"
fi
room=$(df -Ph -- "$(dirname -- "$output")" 2>/dev/null | awk 'NR == 2 { print $4 " free of " $2 " on " $6 }')
printf 'tilo-ci-mold: the link of %s failed (%s): %s; %s\n' \
    "$output" "$said" "$memory" "${room:-room unknown}" >&2
exit "$status"
