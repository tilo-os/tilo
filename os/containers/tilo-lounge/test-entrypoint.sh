#!/usr/bin/env bash
# The Lounge image's entrypoint against a stub daemon: the server configuration
# it writes for the deployment's environment, the identity it hands the daemon,
# and that it refuses an environment the image does not honor instead of
# starting with part of it.
#
# No container: it starts the entrypoint with a `tilo-runtime` on PATH that
# prints its environment and the configuration file, so the whole interface is
# asserted in a second.
#
# usage: test-entrypoint.sh
set -euo pipefail

here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/tilo-lounge.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin"
cat > "$work/bin/tilo-runtime" <<'STUB'
#!/bin/sh
set -eu
env | sort > "$STUB_ENV"
cat "$TILO_SERVER_CONFIG" > "$STUB_CONFIG"
STUB
chmod +x "$work/bin/tilo-runtime"
export STUB_ENV="$work/env" STUB_CONFIG="$work/config"
config_file=$work/server.toml

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

# lounge [NAME=VALUE…]: the entrypoint's daemon invocation, with only the
# environment given here, and a ticket for the empty volume.
lounge() {
  env -i PATH="$work/bin:/usr/bin:/bin" STUB_ENV="$STUB_ENV" STUB_CONFIG="$STUB_CONFIG" \
    TILO_TICKET=tilo1test \
    TILO_SERVER_CONFIG="$config_file" \
    TILO_WORKSPACES_STATE="$work/state" \
    TILO_WORKSPACES_WEB_ENTRY=https://tilo.sh/ \
    "$@" sh "$here/entrypoint.sh"
}

fails_with() {
  local status=0
  "$@" >"$work/out" 2>"$work/err" || status=$?
  [[ $status == 2 ]] || fail "expected a refusal (exit 2), got $status: $(cat "$work/err")"
}

has() { grep -Fqx -- "$1" "$config_file" || fail "the configuration lacks: $1"; }
env_has() { grep -Fqx -- "$1" "$STUB_ENV" || fail "the daemon's environment lacks: $1"; }

# Checking an absent volume creates nothing. An interrupted stack may already
# have chosen the ID and prepared the VM host key before the daemon first runs.
volume="$work/kept volume"
sh "$here/entrypoint.sh" --check-volume "$volume"
[[ ! -e $volume ]] || fail 'checking a fresh volume created it'
mkdir -p "$volume/lounge/server"
printf '%s\n' '4b0d9a52-7b4e-4e0d-9e0e-2b1c2a0c9a11' > "$volume/lounge/workspace-id"
printf 'host key' > "$volume/lounge/server/host-device.key"
lounge TILO_WORKSPACES_STATE="$volume" TILO_SERVER_CONFIG="$volume/server.toml"
env_has "TILO_RUNTIME_PROFILE=$volume"

# The earlier layout may sit beside a current one, under another name, or
# have stopped before it wrote even the first workspace. In every case the
# entrypoint must return before it spends a ticket or writes a configuration.
mkdir -p "$volume/state/tilo/device/own/service/workspaces" "$volume/identity/device/certs"
printf 'cert' > "$volume/identity/device/certs/one.bin"
printf 'pending' > "$volume/credentials/tilo.ticket"
rm "$STUB_ENV"
for earlier in 'lounge/server/server' 'a second name/server/relay' '.another/relay'; do
  mkdir -p "$volume/$earlier"
  fails_with sh "$here/entrypoint.sh" --check-volume "$volume"
  fails_with lounge TILO_WORKSPACES_STATE="$volume" TILO_SERVER_CONFIG="$volume/new.toml"
  grep -Fq "$volume/$earlier" "$work/err" || fail 'the refusal did not locate the earlier server'
  [[ ! -e $STUB_ENV && ! -e $volume/new.toml ]] || fail 'the daemon ran or a configuration was made'
  [[ $(cat "$volume/credentials/tilo.ticket") == pending ]] || fail 'the pending ticket changed'
  rmdir "$volume/$earlier"
done
ln -s missing "$volume/.another/server"
fails_with sh "$here/entrypoint.sh" --check-volume "$volume"
rm "$volume/.another/server"

# A newer store restored without its device must not spend a second ticket.
printf 'record' > "$volume/state/tilo/device/own/service/workspaces/one.workspace"
fails_with lounge TILO_WORKSPACES_STATE="$volume"
grep -Fq 'missing their device identity' "$work/err" || fail 'the missing device was not identified'
mkdir "$volume/identity/device-private"
printf 'device' > "$volume/identity/device-private/keypair.bin"
mv "$volume/identity/device/certs/one.bin" "$work/one.bin"
fails_with lounge TILO_WORKSPACES_STATE="$volume"
[[ ! -e $STUB_ENV && $(cat "$volume/credentials/tilo.ticket") == pending ]] \
  || fail 'the daemon ran or a new ticket replaced the pending one'
mv "$work/one.bin" "$volume/identity/device/certs/one.bin"
records=$volume/state/tilo/device/own/service/workspaces
ln -s missing "$records/two.workspace"
fails_with sh "$here/entrypoint.sh" --check-volume "$volume"
rm "$records/two.workspace"
mv "$records" "$work/records"
ln -s missing "$records"
fails_with sh "$here/entrypoint.sh" --check-volume "$volume"
rm "$records"
mv "$work/records" "$records"
lounge TILO_WORKSPACES_STATE="$volume" TILO_SERVER_CONFIG="$volume/server.toml"
env_has "TILO_RUNTIME_PROFILE=$volume"

# The plain deployment: its web entry and its volume, and a ticket for an empty
# volume, which the daemon spends from the credentials directory.
lounge || fail "the plain deployment did not start: $(cat "$work/err")"
has 'web_entry = "https://tilo.sh/"'
env_has "TILO_SERVER_CONFIG=$config_file"
env_has "TILO_IDENTITY_ROOT=$work/state/identity"
env_has "XDG_STATE_HOME=$work/state/state"
env_has "CREDENTIALS_DIRECTORY=$work/state/credentials"
[[ -s $work/state/credentials/tilo.ticket ]] || fail 'the ticket was not left for the daemon'
grep -Fqx 'tilo1test' "$work/state/credentials/tilo.ticket" || fail 'the ticket is not the one given'
grep -Fq 'packet_relay = ' "$config_file" && fail 'a packet relay was named without one set'

# The deployment's relay becomes the daemon's own setting.
rm -f "$config_file"
lounge TILO_WORKSPACES_LIVE=0.0.0.0:9782 \
  || fail "the populated deployment did not start: $(cat "$work/err")"
has 'packet_relay = "0.0.0.0:9782"'

# A host reached through another relay runs none of its own.
rm -f "$config_file"
lounge TILO_WORKSPACES_LIVE=none || fail "a host reached through a relay did not start: $(cat "$work/err")"
grep -Fq 'packet_relay = ' "$config_file" && fail "a host reached through a relay runs its own"

# A kept workspace carries the entry its founder settles: whom it lets in, at
# which role, and what the directory says of it.
rm -f "$config_file"
lounge TILO_KEPT=4b0d9a52-7b4e-4e0d-9e0e-2b1c2a0c9a11=Lounge \
  TILO_WORKSPACES_ADMISSION=invite TILO_WORKSPACES_DESCRIPTION='Coffee and tea' \
  TILO_WORKSPACES_DEFAULT_ROLE=viewer \
  || fail "a deployment with a kept workspace did not start: $(cat "$work/err")"
has 'id = "4b0d9a52-7b4e-4e0d-9e0e-2b1c2a0c9a11"'
has 'name = "Lounge"'
has 'entry = "invite"'
has 'default_role = "viewer"'
has 'description = "Coffee and tea"'

# The wait list's contact and mail are the entry's own settings; the mail key
# stays where the deployment reads it, never in a workspace's records.
rm -f "$config_file"
lounge TILO_KEPT=4b0d9a52-7b4e-4e0d-9e0e-2b1c2a0c9a11=Lounge \
  TILO_WORKSPACES_ADMISSION=invite \
  TILO_WORKSPACES_WAIT_LIST_MAX=100 \
  TILO_WORKSPACES_CONTACT=hello@lounge.example \
  TILO_WORKSPACES_MAIL_FROM=wait-list@lounge.example \
  TILO_WORKSPACES_MAIL_TEMPLATES=/etc/tilo/mails \
  TILO_WORKSPACES_RESEND_KEY_FILE=/etc/tilo/resend-key \
  TILO_WORKSPACES_LOCAL=1 \
  || fail "a deployment with a wait list did not start: $(cat "$work/err")"
has 'wait_list_max = 100'
has 'contact = "hello@lounge.example"'
has 'mail_from = "wait-list@lounge.example"'
has 'mail_templates = "/etc/tilo/mails"'
grep -Fq 'resend' "$config_file" && fail 'a mail key was written into a workspace record'
env_has 'TILO_WORKSPACES_RESEND_KEY_FILE=/etc/tilo/resend-key'

fails_with lounge TILO_WORKSPACES_ADMISSION=closed
fails_with lounge TILO_WORKSPACES_DEFAULT_ROLE=owner

# A volume that already holds its identity spends no ticket, and needs none.
mkdir -p "$work/spent/identity/device/certs"
printf 'cert' > "$work/spent/identity/device/certs/one.bin"
env -i PATH="$work/bin:/usr/bin:/bin" STUB_ENV="$STUB_ENV" STUB_CONFIG="$STUB_CONFIG" \
  TILO_SERVER_CONFIG="$config_file" TILO_WORKSPACES_STATE="$work/spent" \
  TILO_WORKSPACES_WEB_ENTRY=https://tilo.sh/ \
  sh "$here/entrypoint.sh" || fail "a signed-in volume did not start: $(cat "$work/err")"
[[ ! -s $work/spent/credentials/tilo.ticket ]] || fail 'a signed-in volume kept a ticket it was given'

# A configuration the deployment already wrote is read, not replaced.
printf 'web_entry = "https://elsewhere.example/"\n' > "$config_file"
lounge || fail "a deployment with a configuration did not start: $(cat "$work/err")"
grep -Fqx 'web_entry = "https://elsewhere.example/"' "$config_file" \
  || fail 'the entrypoint replaced the configuration it was given'

# A deployment given its owner's root hands it to the daemon: the volume acts as
# that owner's own device, so the ticket it was also handed is left unspent, and
# an empty volume needs none at all.
root_file=$work/owner-root
printf '%064d\n' 0 > "$root_file"
chmod 600 "$root_file"
rm -f "$config_file"
lounge TILO_WORKSPACES_ROOT_FILE="$root_file" \
  || fail "a deployment given its owner's root did not start: $(cat "$work/err")"
env_has "TILO_WORKSPACES_ROOT_FILE=$root_file"
[[ ! -s $work/state/credentials/tilo.ticket ]] \
  || fail 'a volume given its owner root kept a ticket it was given'
rm -f "$config_file"
env -i PATH="$work/bin:/usr/bin:/bin" STUB_ENV="$STUB_ENV" STUB_CONFIG="$STUB_CONFIG" \
  TILO_SERVER_CONFIG="$config_file" TILO_WORKSPACES_STATE="$work/from-root" \
  TILO_WORKSPACES_WEB_ENTRY=https://tilo.sh/ TILO_WORKSPACES_ROOT_FILE="$root_file" \
  sh "$here/entrypoint.sh" \
  || fail "an empty volume given its owner root did not start: $(cat "$work/err")"

# What the image does not read stops the start rather than running with half
# of the deployment's settings, and so does an owner root it cannot read.
fails_with lounge TILO_WORKSPACES_PERSISTENT=lounge
fails_with lounge TILO_WORKSPACES_ROOT_FILE="$work/no-such-root"
fails_with lounge TILO_WORKSPACES_BOTS='a=b'
fails_with lounge TILO_WORKSPACES_IROH_LISTEN=0.0.0.0:4433

# An empty volume with no ticket, and a deployment with no web entry where the
# entrypoint writes a configuration, both stop the start.
fails_with env -i PATH="$work/bin:/usr/bin:/bin" STUB_ENV="$STUB_ENV" STUB_CONFIG="$STUB_CONFIG" \
  TILO_SERVER_CONFIG="$work/none.toml" TILO_WORKSPACES_STATE="$work/empty" \
  TILO_WORKSPACES_WEB_ENTRY=https://tilo.sh/ sh "$here/entrypoint.sh"
fails_with env -i PATH="$work/bin:/usr/bin:/bin" STUB_ENV="$STUB_ENV" STUB_CONFIG="$STUB_CONFIG" \
  TILO_TICKET=tilo1test TILO_SERVER_CONFIG="$work/other.toml" \
  TILO_WORKSPACES_STATE="$work/state" sh "$here/entrypoint.sh"

echo "ok: the entrypoint writes the server configuration and refuses what the image does not read"
