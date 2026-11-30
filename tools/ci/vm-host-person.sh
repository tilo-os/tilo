#!/usr/bin/env bash
# The session user's Tilo, as on a workstation: a person made here, that person's daemon, which
# tilo-vm adds its VMs to as devices, and that person's own shell, a headless session the daemon
# starts. Adding a device is the person's to confirm on the asking card their shell shows, so the
# run answers it there, through the session's control socket ($TILO_HOST_CONTROL), as a person
# presses it. A micro-VM has no systemd user manager to run the daemon as the person's service,
# so it runs in the background for as long as the check does; its log, and the session's, which
# the daemon starts, go to $1.
#
#   vm-host-person.sh LOG          tools/ci/vm-host-programs.sh installed the programs first
set -euo pipefail
log=$1
control=${TILO_HOST_CONTROL:?"TILO_HOST_CONTROL names the control socket of the person's session"}
# The daemon first: this micro-VM has no systemd user manager, so the CLI cannot start one as
# the person's service, and the login below finds this one answering and founds the person in it.
setsid -f tilo-runtime >"$log" 2>&1 </dev/null
for _ in $(seq 150); do
  tilo device key >/dev/null 2>&1 && break
  sleep 0.2
done
tilo device key >/dev/null 2>&1 || {
  echo "the session user's Tilo daemon did not answer within 30s; its log:" >&2
  cat "$log" >&2
  exit 1
}
tilo login --new-identity >/dev/null
# The person's shell: this asks the daemon to start it, as a desktop's login does, so it is the
# person's own shell to the daemon and its yes on an asking card is theirs.
rm -f "$control"
setsid -f tilo-session --backend headless --size 1280x800 --test-control "$control" \
  >>"$log" 2>&1 </dev/null
for _ in $(seq 300); do
  tilo-control --socket "$control" state-dump >/dev/null 2>&1 && exit 0
  sleep 0.2
done
echo "the person's session did not answer on $control within 60s; the log:" >&2
tail -n 200 "$log" >&2
exit 1
