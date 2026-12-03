#!/usr/bin/env bash
# Make a micro-VM step reachable through t while a check holds it.
#
#   hold-vm.sh LABEL LIFETIME [TOP]
#
# t gives every VM step an attach token (`T_ATTACH_URL`, `T_ATTACH_TOKEN`, `T_ATTACH_JOB`) and
# serves the agent that registers a development VM with its channels; a job registers one by
# running that agent. This starts a shell in the step on a socket of its own and registers it as
# the VM's `console`, so a held check is listed and reached from the session that asked for it:
#
#   t vm list                 the held VM, and how long it has left
#   t vm console JOB          a root shell in the box (Ctrl-] leaves it; the VM keeps running)
#   t vm extend JOB -- 1h     more time, up to LIFETIME
#
# From that shell the guests a check booted are `tilo-vm`'s (as their run's user) and the box's
# own journal is `journalctl`. Nothing listens on the node's network: the agent connects out to
# the t server, which relays the session's connections.
#
# LIFETIME is the step's remaining life in seconds, so the record outlives the check's own steps:
# past it, the agent stops the shell and the VM is attachable no more. TOP bounds `t vm extend`.
#
# A server with no public URL gives jobs no token: this says so and returns, and the check runs
# on with no VM to attach to. Run it in the background (`bash tools/ci/hold-vm.sh ... &`): it
# stays while the agent does.
set -euo pipefail

label=${1:?usage: hold-vm.sh LABEL LIFETIME [TOP]}
lifetime=${2:?usage: hold-vm.sh LABEL LIFETIME [TOP]}
top=${3:-$((lifetime + 3600))}

if [[ -z ${T_ATTACH_URL:-} || -z ${T_ATTACH_TOKEN:-} ]]; then
  echo 'hold-vm: this t server gives jobs no attach token; the VM is not reachable by `t vm`' >&2
  exit 0
fi
for tool in python3 curl; do
  command -v "$tool" >/dev/null || { echo "hold-vm: no $tool; the VM is not reachable by \`t vm\`" >&2; exit 0; }
done

work=$(mktemp -d /var/tmp/hold-vm.XXXXXX)
sock=$work/console.sock
# A shell in the step on a pty of its own, on a socket only this user reaches.
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
shell_pid=
cleanup() { [[ -n ${shell_pid:-} ]] && kill "$shell_pid" 2>/dev/null; rm -rf "$work"; }
trap cleanup EXIT
say() { echo "hold-vm: $*" >/dev/hvc0 2>/dev/null || echo "hold-vm: $*" >&2; }

python3 -I "$here/vm-shell.py" "unix:$sock" &
shell_pid=$!
# A server that died at once would list a VM whose console answers nothing: say why instead.
sleep 1
if ! kill -0 "$shell_pid" 2>/dev/null; then
  echo 'hold-vm: the shell never started; the VM is not reachable by `t vm`' >&2
  exit 0
fi

agent=$work/t-attach-agent.py
# The agent the server that ran this job serves, so it speaks that server's protocol.
curl -fsS --retry 3 -H "authorization: Bearer $T_ATTACH_TOKEN" -o "$agent" \
  "${T_ATTACH_URL%/}/v1/attach-agent/agent.py"

job=${T_ATTACH_JOB:-JOB}
say "$label is up: \`t vm list\`, then \`t vm console $job\` for a shell in it (its journal is journalctl there)"
# The shell lives on the agent's clock: it stops it (and exits) when the lifetime ends or the
# session stops the VM, or sooner when the check ends and the step goes with it.
python3 -I "$agent" --label "$label" --lifetime "$lifetime" --max "$top" --console "unix:$sock" -- \
  sleep "$lifetime"
