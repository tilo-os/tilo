#!/usr/bin/env bash
# Photograph every app of the default collection in the situations its plan names, on the
# session build TILO_NESTED_SESSION_BUILD names, which this never builds
# (dist/dev/nested-session-build.sh). Each picture is taken from a real headless session, driven
# through the session's own dispatch and the controls its windows offer
# (tools/screenshots/run.py).
#
#   tools/ci/app-screenshots.sh OUT [run.py args...]
#
# T_INPUT_APPS narrows the run to some apps, as `t check app-screenshots --input apps="..."`.
# OUT gets the pictures and reports the `app-screenshots` check keeps.
set -euo pipefail

out=${1:?usage: $0 OUT_DIR [args...]}
shift
repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)
cd "$repo_root"

target=$(realpath -m "${CARGO_TARGET_DIR:-target}")
build=$(realpath -m "${TILO_NESTED_SESSION_BUILD:-$target/nested-session}")
[[ -x $build/bin/tilo-session ]] || {
    echo "no session build in $build (dist/dev/nested-session-build.sh)" >&2
    exit 1
}
export TILO_NESTED_SESSION_BUILD=$build
# The screenshots are scripts, not modules: nothing may drop bytecode into the tree.
export PYTHONDONTWRITEBYTECODE=1

# The session runs on the seat a device gives a person (tools/ci/seat.sh).
# shellcheck source=tools/ci/seat.sh
source "$repo_root/tools/ci/seat.sh"
seat_up
trap seat_down EXIT
# Each session starts and serves its own device daemon, as a developer's does: the seat's
# system-unit marker would name the machine's daemon, which this check does not start.
rm -f /usr/lib/systemd/system/tilo-runtime.service

out=$(realpath -m "$out")
rm -rf -- "$out"
mkdir -p -- "$out"
args=()
[[ -n ${T_INPUT_APPS:-} ]] && args+=(--apps "$T_INPUT_APPS")
python3 -I tools/screenshots/run.py --out "$out" "${args[@]}" "$@"
