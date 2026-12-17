#!/usr/bin/env bash
# A refused set-up step stops the stack at once, naming the step and its refusal: no step waits
# on the person a `tilo device add` asks, since no one here answers their card.
#
# No stack starts here: the stack's own person's commands are stand-ins, the founding refusing
# as a tilo that cannot make a person does. Held:
#
#   - a founding step that fails ends stack.sh non-zero, at once, naming the step and what it
#     said;
#   - a `device add` is refused before it can wait, naming the founding act that issues the
#     tickets the stack's computers join with.
#
# usage: test-refused-setup.sh
set -euo pipefail

here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/tilo-sh-refused.XXXXXX")
trap 'rm -rf "$work"' EXIT
faults=0
fault() {
  echo "FAIL: $*" >&2
  faults=$((faults + 1))
}

# The stack's own state, on a state of this test's own. Nothing of it is built, fetched or
# started.
export TILO_SH_STATE=$work/state TILO_SH_REMOTE=0
unset TILO_SH_LOUNGE
# shellcheck source=stack.sh
. "$here/stack.sh"

# The stack's person's own commands are stand-ins: no daemon starts, and the act that makes the
# person refuses.
owner_daemon() { return 0; }
as_owner() {
  case $* in
    "login --new-identity"*)
      printf 'tilo: no daemon made this computer a person\n' >&2
      return 1
      ;;
    *)
      printf 'a command the test does not stand in for: %s\n' "$*" >&2
      return 1
      ;;
  esac
}

# -- a refused founding step ---------------------------------------------------

started=$SECONDS
status=0
(stack_person) > "$work/founded" 2>&1 || status=$?
elapsed=$((SECONDS - started))
((status != 0)) || fault "a refused founding step ended 0"
((elapsed < 10)) || fault "a refused founding step took ${elapsed}s: nothing may wait for a person"
grep -Fq 'tilo made no person for the stack' "$work/founded" \
  || fault "the step that failed, with its refusal, is not named: $(cat "$work/founded")"

# -- the add, which no step of the stack may wait on ---------------------------

started=$SECONDS
status=0
(owner_person device add --server --json --no-wait) > "$work/add" 2>&1 || status=$?
elapsed=$((SECONDS - started))
((status != 0)) || fault "a device add in the stack ended 0"
((elapsed < 10)) || fault "a device add in the stack took ${elapsed}s: nothing may wait for a person"
grep -Fq 'founding act' "$work/add" \
  || fault "the add is not refused for the founding act that issues the tickets: $(cat "$work/add")"
status=0
(owner_tilo device add --server --json) > "$work/add-tilo" 2>&1 || status=$?
((status != 0)) || fault "a device add through owner_tilo ended 0"

# Check before claiming the checkout, stopping services or wiping state.
# Holding the lock also keeps a broken preflight from actually starting a stack.
mkdir -p "$state/home/second/server/server/workspaces" "$state/server/lounge"
printf 'old checkout' > "$state/checkout"
exec 8>"$state/lock"
flock -n 8
refused_before_lock() {
  local reason=$1 status=0
  shift
  bash "$here/stack.sh" "$@" > "$work/preflight" 2>&1 || status=$?
  [[ $status != 0 ]] && grep -Fq "$reason" "$work/preflight" \
    || fault "stack.sh $* missed $reason: $(cat "$work/preflight")"
  [[ $(cat "$state/checkout") == 'old checkout' && ! -e $state/lock.pid ]] \
    || fault "stack.sh $* took over a state it could not serve"
}
refused_before_lock 'earlier workspace server' up
refused_before_lock 'earlier workspace server' up --fresh
refused_before_lock 'earlier workspace server' restart --detach api server
refused_before_lock 'earlier workspace server' restart api
mv "$state/home/second/server" "$state/server/lounge/server"
refused_before_lock 'earlier workspace server' restart home

# A stack that already admitted its person may not invent a missing ID or root.
mv "$state/server/lounge/server" "$work/earlier"
: > "$state/server/lounge/workspace-id.admitted"
refused_before_lock 'workspace ID or owner root' up
printf 'old id' > "$state/server/lounge/workspace-id"
refused_before_lock 'workspace ID or owner root' restart server
mkdir -p "$state/secrets"
printf 'owner root' > "$state/secrets/workspace-root-lounge"
refused_before_lock 'missing its workspace record' restart server

# Records can predate admission. Even a restart that just prepares the
# shared secrets must refuse a lost owner root before changing anything.
rm "$state/server/lounge/workspace-id.admitted"
records=$state/server/state/tilo/device/own/service/workspaces
mkdir -p "$records" "$state/server/identity/device/certs" "$state/server/identity/device-private"
printf 'device' > "$state/server/identity/device-private/keypair.bin"
printf 'cert' > "$state/server/identity/device/certs/one.bin"
printf 'record' > "$records/old id.workspace"
mv "$state/secrets/workspace-root-lounge" "$work/root"
refused_before_lock 'workspace ID or owner root' restart api
[[ ! -e $state/secrets/workspace-root-lounge ]] || fault 'a second owner root was made'
mv "$work/root" "$state/secrets/workspace-root-lounge"
mv "$state/server/lounge/workspace-id" "$work/id"
refused_before_lock 'workspace ID or owner root' up
mv "$work/id" "$state/server/lounge/workspace-id"
check_server_volumes || fault 'a complete workspace before admission was refused'
exec 8>&-

if ((faults)); then
  echo "FAIL: $faults things stack.sh does with a refused set-up step did not hold" >&2
  exit 1
fi
echo "ok: a refused set-up step ends the stack at once, naming the step and its refusal, and the stack refuses a device add rather than wait for a person"
