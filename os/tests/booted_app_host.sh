#!/usr/bin/env bash
# Whose account an app's code runs as on a booted Tilo: never the device daemon's (`tilo`).
#
#   "$TILO_GUEST_TESTS/booted-app-host.sh" "$TILO_PASS" "$packet_version"   # a booted, signed-in dev VM
#
# An app is an untrusted package, and the device's daemon runs as the device's account. What the
# daemon starts with no person's session (a held connection, a capture) it hands to the device's
# app host instead: `tilo-app-host.socket`, whose every connection systemd serves with one
# `tilo-app-host@.service` as the unprivileged `tilo-app` account, which runs the launch. The
# daemon also starts each tilolang app's process through that host.
#
# This proves both on a booted image, through the paths the image ships: the socket systemd
# serves, a launch ordered on it as the daemon orders one (with no person's session), and the
# tilolang process the daemon starts when a window of Notes opens. Nothing an app runs is owned by
# `tilo`. Needs the desktop signed in; the password for `sudo` is the argument (the app host's
# socket is the daemon's account's alone). Exit codes: 0 every claim held; 1 one did not.
set -uo pipefail

pass="${1:-${TILO_PASS:-}}"
fail=0
ok() { printf 'ok    %s\n' "$*"; }
bad() {
  printf 'FAIL  %s\n' "$*" >&2
  fail=1
}

export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
SOCKET=/run/tilo-app-host.sock

# Run as root here, the password from the caller: only the daemon's account and root may
# connect to the app host.
as_root() { printf '%s\n' "$pass" | sudo -S -p '' "$@"; }

# --- 0. the account and the socket the image ships ---------------------------
uid="$(id -u tilo-app 2>/dev/null)"
if [ -n "$uid" ]; then
  ok "tilo-app is an account of the image (uid $uid)"
else
  bad "the image has no tilo-app account: an app with no person's session cannot run as one"
  exit 1
fi
if [ -S "$SOCKET" ]; then
  owner_mode="$(stat -c '%U %a' "$SOCKET" 2>/dev/null)"
  if [ "$owner_mode" = "tilo 600" ]; then
    ok "$SOCKET is the daemon's alone ($owner_mode)"
  else
    bad "$SOCKET is $owner_mode, expected the daemon's account alone (tilo 600)"
  fi
else
  bad "no app host socket at $SOCKET: systemd serves none"
  exit 1
fi

work="$(mktemp -d)"
client="$work/order.py"
# The daemon's order and the host's answer, as `runtime_portal::app_host` packets them: the
# version, the message, one postcard value. The launch ordered runs `/bin/sh -c 'id -u >&2'`, and
# what it says on its error output comes back on the connection it was started on.
cat > "$client" <<'PY'
import os
import socket
import struct
import sys


def varint(n):
    out = bytearray()
    while True:
        byte = n & 0x7F
        n >>= 7
        out.append(byte | (0x80 if n else 0))
        if not n:
            return bytes(out)


def vec(data):
    return varint(len(data)) + data


def take_varint(data, at):
    shift = value = 0
    while True:
        byte = data[at]
        at += 1
        value |= (byte & 0x7F) << shift
        if not byte & 0x80:
            return value, at
        shift += 7


header = bytes([0xFF, int(sys.argv[1])])
sock = socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET)
sock.settimeout(30)
sock.connect("/run/tilo-app-host.sock")

# ToHost::Order { program, args, env, grants }: /bin/sh -c 'id -u >&2', no environment of its
# own and no grants.
args = [b"-c", b"id -u >&2"]
order = header + b"\x00" + vec(b"/bin/sh") + varint(len(args))
for arg in args:
    order += vec(arg)
order += varint(0) + b"\x00"
sock.send(order)


def receive():
    data, ancillary, _flags, _address = sock.recvmsg(65536, socket.CMSG_SPACE(16 * 4))
    return data, ancillary


said = b""
while True:
    data, ancillary = receive()
    if data[:2] != header or not data[2:]:
        sys.exit(f"the app host answered something else: {data!r}")
    kind = data[2]
    if kind == 2:  # Said, before it started
        length, at = take_varint(data, 3)
        said += data[at : at + length]
        continue
    if kind == 1:  # Refused
        length, at = take_varint(data, 3)
        sys.exit(f"the app host refused the order: {data[at:at + length].decode()}")
    if kind != 0:
        sys.exit(f"the app host did not start it: {data!r}")
    # It pins the launch with a pidfd it passes back; close it, this client keeps no record.
    for level, kind_of, content in ancillary:
        if level == socket.SOL_SOCKET and kind_of == socket.SCM_RIGHTS:
            for (fd,) in struct.iter_unpack("i", content[: len(content) // 4 * 4]):
                os.close(fd)
    break

# ToHost::Release { native, collab, identity, blobs, links }: nothing is handed.
sock.send(header + b"\x01" + bytes(4) + b"\x00")

while True:
    data, _ancillary = receive()
    if data[:2] != header or not data[2:]:
        sys.exit(f"the app host said something unreadable: {data!r}")
    kind = data[2]
    if kind == 2:  # Said
        length, at = take_varint(data, 3)
        said += data[at : at + length]
    elif kind == 3:  # Ended
        break
sys.stdout.write(said.decode(errors="replace"))
PY

answer="$(as_root python3 "$client" "${2:?runtime portal packet version}")"
as_root_ran=$?
if [ "$as_root_ran" -eq 0 ] && [ "$answer" = "$uid" ]; then
  ok "the app host ran a launch with no person's session as tilo-app (uid $answer)"
else
  bad "a launch ordered of the app host did not run as tilo-app: it said '${answer}' (status $as_root_ran)"
fi

# --- 1. a tilolang process the daemon started --------------------------------
notes_windows() {
  tilo-control windows --json 2>/dev/null \
    | python3 -c 'import json,sys; [print(w.get("resource") or "desktop:tab:%s" % w["tab"]) for w in json.load(sys.stdin) if w.get("app_id") == "so.tilo.notes"]'
}
close_notes() {
  local window
  for window in $(notes_windows); do
    tilo do "$window#close-tab" >/dev/null 2>&1 || true
  done
}
trap 'close_notes; rm -rf "$work"' EXIT
close_notes

# A visible window and the daemon's background process run the same binary.
# Only the former has a tilolang-window launcher in its ancestry. Classify
# the executable itself, not bwrap processes whose arguments name it.
hosted_processes() {
  ps -eo pid=,ppid=,uid=,args= | awk -v login="$(id -u)" '
    { parent[$1] = $2 }
    $4 == "/usr/bin/tilo-launcher" && $5 == "tilolang-window" && $3 == login { window[$1] = 1 }
    $4 ~ /\/bin\/tilolang-process$/ { owner[$1] = $3 }
    END {
      for (pid in owner) {
        p = pid
        while (p in parent && p > 1 && !window[p] && seen[p] != pid) {
          seen[p] = pid
          p = parent[p]
        }
        if (!window[p] || owner[pid] != login) print owner[pid]
      }
    }' | sort -u
}

if ! tilo open notes >/dev/null 2>&1; then
  bad "tilo open notes failed: no window opened, so no tilolang process started"
else
  owners=""
  for _ in $(seq 1 90); do
    owners="$(hosted_processes)"
    [ -n "$owners" ] && break
    sleep 1
  done
  if [ -z "$owners" ]; then
    bad "no hosted tilolang process runs 90 s after Notes opened"
  elif [ "$owners" = "$uid" ]; then
    ok "all hosted tilolang processes run as tilo-app (uid $uid)"
  else
    bad "expected only tilo-app (uid $uid) to run hosted tilolang processes, found $owners"
  fi
fi

# Nothing else of an app runs as the daemon either: no launch of it, and no tilolang process.
daemons_apps="$(ps -eo user=,args= \
  | awk '$1 == "tilo" && ($0 ~ /tilo-launcher (run|host|tilolang-process)/ || $0 ~ /bin\/tilolang-process/)')"
if [ -z "$daemons_apps" ]; then
  ok "no app's process runs as the daemon's account"
else
  bad "an app's process runs as the daemon's account tilo:
$(printf '%s\n' "$daemons_apps" | sed 's/^/      /')"
fi

if [ "$fail" -eq 0 ]; then
  exit 0
fi
exit 1
