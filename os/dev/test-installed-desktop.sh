#!/usr/bin/env bash
# The installed desktop as a person meets it, on a throwaway overlay of an
# installed dev disk: the sign-in screen, first use, the apps, input plugged in
# after login, the lock screen, and what makes the disk a dev VM.
#
# Every step drives the guest the way a person or its device admin does: keys
# reach it through QEMU's keyboard, the UI is read back over AT-SPI by an
# external client, and the admin's own ssh login runs the action checks. No
# test-only minting or bypass enters the image.
#
# Usage: os/dev/test-installed-desktop.sh DISK_QCOW2 [--out DIR] [--display gl|2d]
#                                         [--base-digest sha256:...] [--admin-only|--browser-only|--call-only|--flatpak-only|--notes-only|--history-only|--input-only|--store-only|--updates-only]
# --admin-only stops after first use and the device admin actions.
# --flatpak-only installs, opens and removes a Flathub app.
# --call-only starts a call from search in the new workspace.
# --notes-only also creates a note and checks saving, nesting and pasting an image.
# --browser-only loads a guest page and duplicates a Browser tab.
# --store-only follows the update and rollback with a Flathub install in the same session.
# --updates-only exercises packaged launches, updates and rollback.
# --input-only checks hot-plug, touch typing, lock and unlock.
# --history-only exercises sustained typing, reopening and History.
#
# DISK_QCOW2 is never booted or modified. --base-digest is the OS image the dev
# image was built on, which the device's status step must report. The live system update is
# os-dev-check's (tools/ci/publish/os-dev-check.sh).
set -euo pipefail

dev_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$dev_dir/../.." && pwd)"
vm="$dev_dir/vm.sh"
base="${1:?usage: test-installed-desktop.sh DISK_QCOW2 [--out DIR] [--display gl|2d] [--base-digest sha256:...]}"
shift
out="$PWD/installed-desktop-artifacts"
display="${TILO_VM_DISPLAY:-gl}"
base_digest=""
focus=
while [ "$#" -gt 0 ]; do
  case "$1" in
    --admin-only|--browser-only|--call-only|--flatpak-only|--notes-only|--history-only|--input-only|--store-only|--updates-only) focus=$1; shift ;;
    --out) out="${2:?--out needs a directory}"; shift 2 ;;
    --display) display="${2:?--display needs gl or 2d}"; shift 2 ;;
    --base-digest) base_digest="${2:?--base-digest needs a digest}"; shift 2 ;;
    *) printf 'unknown option: %s\n' "$1" >&2; exit 2 ;;
  esac
done
case "$display" in gl|2d) ;; *) echo '--display must be gl or 2d' >&2; exit 2 ;; esac
[ -f "$base" ] || { printf 'disk not found: %s\n' "$base" >&2; exit 1; }
base="$(cd "$(dirname "$base")" && pwd)/$(basename "$base")"
out="$(mkdir -p "$out" && cd "$out" && pwd)"

export TILO_USER="${TILO_USER:-tester}"
export TILO_PASS="${TILO_PASS:-tilo}"
arch="${TILO_VM_ARCH:-$(uname -m)}"
# Short: QEMU's monitor and console sockets live here (108-byte AF_UNIX limit).
export TILO_RUN="${TILO_DESKTOP_RUN:-/var/tmp/tilo-desktop-$arch}"
export TILO_SSH_PORT="${TILO_DESKTOP_SSH_PORT:-2222}"
export TILO_DISK="$TILO_RUN/disk.qcow2"

# What the run was doing when it failed, and the sentence a `die` gave. The
# last lines of a failed run repeat them after every dump, so a red names its
# own cause instead of ending in whichever journal the cleanup read last. Each
# step is also said when it starts, so a run that has to be killed leaves the
# step it was in as its last line.
step='created the overlay disk'
cause=''
at() { step="$*"; note "at: $*"; }
die() { cause="$*"; printf 'installed desktop: %s\n' "$*" >&2; exit 1; }
note() { printf 'installed desktop: %s\n' "$*" >&2; }
# No guest command holds the check to its whole timeout: a guest that stops
# answering fails the step it was in, within this bound, and the cleanup below
# dumps what it was waiting on. A step that genuinely needs longer says so at
# its own call (`TILO_SSH_BOUND=...`).
export TILO_SSH_BOUND="${TILO_SSH_BOUND:-900}"
# The failure's own account: the user's journal, and the sign-in side of it,
# which is greetd's and the greeter's rather than the signed-in person's.
session_journal() {
  "$vm" ssh 'journalctl -b --no-pager -o short-monotonic -n 300 _UID=$(id -u)' || true
  "$vm" ssh 'journalctl -b --no-pager -o short-monotonic -n 200 -u greetd.service' || true
  "$vm" ssh 'journalctl -b --no-pager -o short-monotonic -n 200 \
    | grep -aE "tilo-greeter|greetd|cage|tilo-session" | tail -n 120' || true
}
# A session that never published its ready record: what the session made in its
# runtime directory, and the user units it runs.
session_state() {
  "$vm" ssh 'printf "runtime dir: %s\n" "$XDG_RUNTIME_DIR/tilo-session"
    ls -la "$XDG_RUNTIME_DIR/tilo-session" 2>&1
    systemctl --user --failed --no-pager 2>&1
    systemctl --user list-units --no-pager "tilo*" 2>&1' || true
}

rm -rf -- "$TILO_RUN"
install -d -m 0700 "$TILO_RUN"

# Any failing check leaves the guest's own account of it in the log: failed
# units and this boot's warnings (the user reads the system journal through
# wheel), before the VM goes away.
cleanup() {
  local rc=$?
  trap - EXIT
  kill "$sampler" 2>/dev/null || true
  if [ "$rc" -ne 0 ]; then
    # The update test captures the Store at the failed interaction. Keep
    # that frame next to its AT-SPI diagnostics before removing the overlay.
    if [[ -s $TILO_RUN/store-failure.png ]]; then
      cp "$TILO_RUN/store-failure.png" "$out/" || note "could not keep the Store screenshot"
    fi
    TILO_SSH_BOUND=60 "$vm" ssh 'systemctl --failed --no-pager; journalctl -b --no-pager -o short-monotonic -p warning -n 200' || true
    # The audit writes its findings at info priority.
    TILO_SSH_BOUND=30 "$vm" ssh 'journalctl -b --no-pager -o cat -u tilo-security-audit.service --grep="^\[FAIL\]"' || true
    # A service that restarts can be absent from --failed. The reason a
    # repair entry was not staged can also be logged below warning priority.
    TILO_SSH_BOUND=30 "$vm" ssh 'journalctl -b --no-pager -o short-monotonic -n 60 -u fs.service -u tilo-store-volume.service -u tilo-boot-entries.service -u tilo-esp-write@boot-entries.service' || true
    # The session's own account: the compositor logs to its state directory.
    TILO_SSH_BOUND=60 "$vm" ssh 'journalctl -b --no-pager -o short-monotonic -n 400 _UID=$(id -u)' \
      > "$out/session-journal.txt" 2>&1 || true
    TILO_SSH_BOUND=60 "$vm" ssh 'cat "$HOME"/.local/state/tilo/session-logs/*.log' \
      > "$out/compositor-session.log" 2>&1 || true
    # A compositor the watchdog ended for freezing records every thread's stack.
    TILO_SSH_BOUND=60 "$vm" ssh 'cat "$HOME"/.cache/tilo/crashes/*-freeze.log 2>/dev/null' \
      > "$out/compositor-freeze.log" 2>&1 || true
    # Sign-in is greetd's to answer: its journal is where a refused passcode or a
    # session that never started says so.
    TILO_SSH_BOUND=60 "$vm" ssh 'journalctl -b --no-pager -o short-monotonic -n 200 -u greetd.service' \
      > "$out/greetd-journal.txt" 2>&1 || true
    # The device's daemon says who signed in, and answers the sign-in the link its
    # session reads the person's workspaces on: a desktop that paints nothing shows
    # why there, not in the session's own log.
    TILO_SSH_BOUND=60 "$vm" ssh 'journalctl -b --no-pager -o short-monotonic -n 200 -u tilo-runtime.service' \
      > "$out/runtime-service-journal.txt" 2>&1 || true
    # A greeter that never accepts input is a person who cannot sign in: the
    # devices the kiosk's seat could open, which input it recorded as having,
    # and what the greeter itself said of its seats, are what says why.
    TILO_SSH_BOUND=60 "$vm" ssh 'ls -l /dev/input/ 2>&1; printf "the greeter\x27s input record: "; cat /run/tilo-greeter/input 2>&1; journalctl -b -t tilo-greeter --no-pager -o short-monotonic -n 200' \
      > "$out/greeter-input.txt" 2>&1 || true
    TILO_SSH_BOUND=60 "$vm" ssh 'loginctl list-sessions --no-legend; systemctl status "session-*.scope" --no-pager' \
      > "$out/session-scope.txt" 2>&1 || true
    # What asked polkit, and which action it named: a privileged question
    # nobody answers is asked again, and only polkitd's own account says who
    # asked.
    TILO_SSH_BOUND=60 "$vm" ssh 'journalctl -b --no-pager -o short-monotonic -n 200 -u polkit.service' \
      | tee "$out/polkit-journal.txt" >&2 || true
    # The session's own polkit agent names the action and the process that
    # asked, whether polkitd says anything or not.
    TILO_SSH_BOUND=60 "$vm" ssh 'journalctl -b --no-pager -o short-monotonic | grep -a "shell::polkit" | tail -n 40' \
      | tee -a "$out/polkit-journal.txt" >&2 || true
    # The processes those lines named, while they still run: the action's
    # requester in full.
    TILO_SSH_BOUND=60 "$vm" ssh 'pids=$(journalctl -b --no-pager -o cat | sed -n "s/.*requester=\([0-9][0-9]*\).*/\1/p" | sort -u | tr "\n" " "); [ -z "$pids" ] || ps -o pid,ppid,user,args -p $pids' \
      | tee -a "$out/polkit-journal.txt" >&2 || true
  fi
  "$vm" stop >/dev/null 2>&1 || true
  cp -f "$TILO_RUN/qemu.log" "$TILO_RUN/serial.log" "$TILO_RUN"/*.png "$out/" 2>/dev/null || true
  rm -f -- "$TILO_DISK"
  printf '%s\n' "$rc" > "$out/exit-status.txt"
  if [ "$rc" -ne 0 ]; then
    # After every dump above, so the run's own last word is why it failed.
    if [ -n "$cause" ]; then
      printf 'installed desktop: %s\n' "$cause" | tee "$out/failure.txt" >&2
    else
      printf 'installed desktop: failed at: %s\n' "$step" | tee "$out/failure.txt" >&2
    fi
  fi
  exit "$rc"
}
sampler=
trap cleanup EXIT
# A check that ends the run (its timeout) still leaves the same account: exit
# through the cleanup so the guest's journals and the step it was in are kept.
trap 'TILO_SSH_BOUND=20; exit 124' TERM INT

"$vm" tool qemu-img create -f qcow2 -F qcow2 -b "$base" "$TILO_DISK" >/dev/null
at 'booting the guest'
"$vm" boot "--$display"
# The boot check below counts the time the boot waited on this host (its disk,
# its CPUs) apart from the image's own, from what the guest records while it
# boots: from as soon as it answers SSH until five minutes after it started,
# twice a second, its uptime, I/O pressure total and CPU steal.
host_samples=/tmp/tilo-boot-host-samples
sample_host_wait() {
  local attempt
  for attempt in $(seq 1 150); do
    "$vm" ssh "while read -r up _ < /proc/uptime && [ \${up%.*} -lt 300 ]; do
        printf '%s %s %s\n' \$up \$(sed -n 's/^full .*total=//p' /proc/pressure/io) \
          \$(awk '\$1 == \"cpu\" { print \$9 }' /proc/stat) >> $host_samples; sleep 0.5; done" \
      >/dev/null 2>&1 && return 0
    sleep 1
  done
}
sample_host_wait >/dev/null 2>&1 &
sampler=$!
at 'waiting for the greeter'
"$vm" wait
for attempt in $(seq 1 60); do
  "$vm" ssh true >/dev/null 2>&1 && break
  if [ "$attempt" = 60 ]; then
    "$vm" serial | tail -120
    die "no SSH after boot"
  fi
  sleep 2
done
kvm=0
python3 "$dev_dir/probe-kvm.py" "$arch" >/dev/null 2>&1 && kvm=1

# Fixed QEMU hardware makes this a stable regression check. Keep a generous
# ceiling for shared-host variance while still catching a newly serialized
# network wait, initramfs stall, or service timeout. Before the login: it
# checks the greeter's login endpoint, which greetd removes once the session
# has started.
at 'the boot to a usable greeter'
if ! "$vm" with-tests "TILO_BOOT_USERSPACE_BUDGET_SEC=20 TILO_BOOT_HOST_SAMPLES=$host_samples \"\$TILO_GUEST_TESTS/boot-performance-check.sh\"" \
     2>&1 | tee "$out/boot-gate.log"; then
  # The gate's own last line is its verdict; a red ends on it rather than on
  # the report it printed first.
  die "the boot to a usable greeter did not pass: $(tail -n 1 "$out/boot-gate.log")"
fi

# The device's daemon is a system service: at the greeter, before anyone signs in, it runs as
# `tilo` with the machine's device key and answers the device's actions, whether or not anyone's
# certificate names the device yet.
at "the device daemon's actions at the greeter"
"$vm" ssh "printf '%s\n' '$TILO_PASS' | sudo -S -p '' sh -c '
  systemctl is-active --quiet tilo-runtime.service || { systemctl status --no-pager tilo-runtime.service; exit 1; }
  [ \"\$(systemctl show -p User --value tilo-runtime.service)\" = tilo ] || exit 1
  for _ in \$(seq 1 30); do
    journalctl -b -u tilo-runtime.service -o cat | grep -Fq \"actions on its native endpoint\" && exit 0
    sleep 1
  done
  journalctl -b -u tilo-runtime.service -o cat | tail -40; exit 1'" \
  || die "tilo-runtime.service does not answer the device's actions before sign-in"

# The sign-in screen as a person meets it, judged from the frames QEMU scans
# out: whole before any input and while the pointer moves, each keystroke on
# screen within the latency bound and repainting only the field, and a wrong
# passcode answered with a plain sentence on a steady frame.
at 'the sign-in screen'
"$vm" greeter-acceptance "$out/greeter"

# The disk holds one account, so the greeter shows its personal form: the
# account is chosen and the passcode field has focus.
at 'signing in'
"$vm" login --passcode-only "$TILO_PASS"

# A fresh installed user: the compositor's first use of this computer, whose
# controls go through the AT-SPI provider, each resulting tree transaction
# observed, and whose finishing uses ordinary keyboard input. The artifact poll
# is the barrier between Create and the final screen.
#
# The compositor owns its bus name as soon as its services are up, seconds
# before it has drawn anything: on a CPU rasterizer the first frame follows the
# shell's own startup. The desktop is on screen once the session publishes its
# ready record, written after every output has shown its first frame, so that
# is what this step waits for before it judges the pixels.
for attempt in $(seq 1 90); do
  # A guest that stopped answering must not hold the boot for the check's
  # whole timeout: each probe is bounded, so the failure path below runs.
  TILO_SSH_BOUND=10 "$vm" ssh 'test -s "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/tilo-session/desktop-ready"' && break
  if [ "$attempt" = 90 ]; then
    # The serial is read on this host and always available; the journal needs
    # the guest, so it is bounded too and its own silence is the evidence.
    "$vm" serial | tail -200
    TILO_SSH_BOUND=20
    session_journal
    session_state
    die "the desktop did not come on screen after sign-in"
  fi
  sleep 1
done
sleep 2
# The session that sign-in started is on screen, fully painted.
at 'the painted desktop after sign-in'
"$vm" check-frame 05-after-login "$out/greeter"
# Password fields refuse Copy and Cut. Typed and copied with the real
# keyboard, ordinary chrome text reaches the session clipboard while the
# backup passphrase leaves it holding what it held.
at "the first-use flow's secret fields"
# A privileged question nobody can answer is asked again and again, and the
# system's own account of it names the action and the process that asked.
# Reported, not guarding: what it says is what a person would hit.
polkit_denied=$(TILO_SSH_BOUND=60 "$vm" ssh \
  'journalctl -b --no-pager -o cat | grep -c "pam_tilo(polkit-1:auth): conversation failed" || true' \
  2>/dev/null || true)
if [ "${polkit_denied:-0}" -gt 2 ]; then
  note "polkit authentication failed its conversation $polkit_denied times; what asked follows"
  TILO_SSH_BOUND=60 "$vm" ssh \
    'journalctl -b --no-pager -o short-monotonic -n 120 -u polkit.service' >&2 || true
  TILO_SSH_BOUND=60 "$vm" ssh \
    'journalctl -b --no-pager -o short-monotonic | grep -a "shell::polkit" | tail -n 40' >&2 || true
fi
"$vm" test native-atspi-smoke.sh oobe-copy-plain
"$vm" type tiloplainprobe
"$vm" keys ctrl-a ctrl-c
"$vm" test native-atspi-smoke.sh clipboard-is tiloplainprobe
"$vm" test native-atspi-smoke.sh oobe-copy-secret
"$vm" type tilosecretprobe42
"$vm" keys ctrl-a ctrl-c ctrl-x
"$vm" test native-atspi-smoke.sh clipboard-keeps tilo-clipboard-sentinel tilosecretprobe42
"$vm" test native-atspi-smoke.sh oobe-actions
at 'the identity ceremony'
for attempt in $(seq 1 60); do
  # The account's person, in the store the account keeps (identity/accounts/<uid>), and the
  # certified chain in the device's identity root.
  TILO_SSH_BOUND=30 "$vm" ssh 'test -n "$(ls "$HOME"/.config/tilo/identity/accounts/"$(id -u)"/identity-*.json 2>/dev/null)" && test -n "$(ls /var/lib/tilo/device/certs/*.bin 2>/dev/null)"' && break
  if [ "$attempt" = 60 ]; then
    "$vm" serial | tail -120
    session_journal
    die "the identity ceremony did not produce the certified chain"
  fi
  sleep 1
done
# The ready screen is finished with the keyboard: the screen puts focus on
# its primary action, and Return takes it.
"$vm" test native-atspi-smoke.sh oobe-ready
"$vm" test native-atspi-smoke.sh oobe-finish-focused
"$vm" keys ret
"$vm" test native-atspi-smoke.sh oobe-finished

# Before first use the account can only found an identity. A repeat sign-in
# must now find the person without being told who they are. The shell link
# travels as a file descriptor alongside the reply, never as a JSON token.
at 'the sign-in a person makes again'
repeat=$(TILO_SSH_BOUND=180 "$vm" ssh "printf '%s\n' '$TILO_PASS' | sudo -S -p '' /usr/bin/tilo do seats#signed-in \"uid=\$(id -u)\" --json") \
  || die "the sign-in a person makes again was refused"
jq -e '.status == "ok" and .result.shell == true and .result.founding != true
       and (.result.person | strings | test("^[0-9a-f]{64}$"))' <<<"$repeat" >/dev/null \
  || die "repeat sign-in did not grant the registered person a shell"

# The device admin drives the session over SSH through the action model.
# The focused run uses the same login and checks as the full desktop run.
admin_actions() {
  at "the device admin's actions"
  "$vm" test installed-admin-actions.sh
}
create_and_save_note() {
  local typed_sentence packet_version
  # Typing in a note is a keyboard's job: the sentence reaches Notes as key
  # presses, and the document reads back exactly what was typed, saved.
  at 'creating a note'
  typed_sentence='The quick brown fox jumps over the lazy dog, twice!'
  "$vm" test installed-atspi-apps.sh 'type-into Notes "New note" --field "Block text" --state /tmp/notes-typing'
  # Check ownership while the window is known to be open. A second launch
  # can outlive its cleanup and intercept the next keyboard test.
  at "the app host's account"
  packet_version=$(sed -n 's/^pub const VERSION: u8 = \([0-9]*\);$/\1/p' \
    "$repo/crates/core/runtime-portal/src/packet.rs")
  [[ $packet_version =~ ^[0-9]+$ ]] || die "could not read the runtime portal packet version"
  "$vm" test booted-app-host.sh "$TILO_PASS" "$packet_version"

  at 'typing into Notes'
  "$vm" type "$typed_sentence"
  "$vm" test installed-atspi-apps.sh "typed '$typed_sentence' --state /tmp/notes-typing --status Saved"
}
edit_notes() {
  at "nesting the second paragraph in Notes"
  # Tab in a note nests the line under the one above instead of moving focus.
  "$vm" test installed-atspi-apps.sh 'type-into Notes "New note" --field "Block text" --state /tmp/notes-nesting'
  "$vm" type one
  "$vm" keys ret
  "$vm" type two
  "$vm" keys tab
  "$vm" test installed-atspi-apps.sh 'described "two" "Level 2" --state /tmp/notes-nesting'

  at "pasting an image into Notes"
  # A screenshot copied elsewhere pastes into a note as an image with Ctrl+V,
  # kept by the document media service.
  "$vm" test installed-atspi-apps.sh 'type-into Notes "New note" --field "Block text" --state /tmp/notes-image'
  "$vm" test native-atspi-smoke.sh copy-image
  "$vm" keys ctrl-v
  "$vm" test installed-atspi-apps.sh 'present Notes "Picture" --state /tmp/notes-image'
}

long_note_history() {
  local long_note
  at "reopening a long note and its history"
  # A note typed for minutes keeps thousands of changes in its history. It still
  # reopens and opens its History within budget. Keep the external timing
  # separate from the app's first-frame measurements in the session log.
  long_note=$(python3 -c 'words = "sidebar flickers when a note is renamed twice then the search field loses focus "; print((words * (2000 // len(words) + 1))[:2000])')
  "$vm" test installed-atspi-apps.sh 'type-into Notes "New note" --field "Block text" --state /tmp/notes-history'
  "$vm" type "$long_note"
  "$vm" test installed-atspi-apps.sh "typed '$long_note' --state /tmp/notes-history --status Saved"
  "$vm" test installed-atspi-apps.sh "reopen-history Notes so.tilo.notes --expect-text '$long_note'" \
    | tee "$out/notes-history.log"
}

check_startup() {
  local -a startup_judgement=()
  # Every app opened above logged its time from process start to first frame,
  # held to its cold-start budget; an emulated CPU only reports them.
  at "the apps' start times"
  [ "$kvm" = 1 ] || startup_judgement=(--report-only)
  "$vm" ssh "$(python3 "$repo/scripts/vm-acceptance/app_startup_check.py" --probe)" \
    | python3 "$repo/scripts/vm-acceptance/app_startup_check.py" "${startup_judgement[@]}" \
        --require so.tilo.notes --history "$out/notes-history.log"
}

check_input() {
  local usb_kbd usb_kbds touch_log touch_helper
  # Keyboards plugged in after login reach the running compositor: a USB
  # keyboard hot-added on QEMU's bus and removed again, listed in the
  # compositor's input snapshot as opened and dropped.
  usb_kbd='QEMU QEMU USB Keyboard'
  at 'input plugged in after sign-in'
  usb_kbds=$("$vm" test input-hotplug-check.sh "count '$usb_kbd'")
  "$vm" cmd 'device_add usb-kbd,id=hotplug-kbd'
  "$vm" test input-hotplug-check.sh "wait-count '$usb_kbd' $((usb_kbds + 1))"
  "$vm" cmd 'device_del hotplug-kbd'
  "$vm" test input-hotplug-check.sh "wait-count '$usb_kbd' $usb_kbds"

  # A touchscreen plugged in after login brings up the on-screen keyboard: a tap
  # on the search field shows it, and taps on three of its letter keys type into
  # the field, read back over AT-SPI. Root owns the touchscreen; the session
  # user's client says where to tap.
  touch_log="$TILO_RUN/touch.log"
  at 'the on-screen keyboard'
  "$vm" with-tests "printf '%s\\n' '$TILO_PASS' | sudo -S -p '' \"\$TILO_GUEST_TESTS/input-hotplug-check.sh\" touchscreen \"\$XDG_RUNTIME_DIR/tilo/input-state.json\" \"/run/user/\$(id -u)/tilo-touch\" \"\$(id -un)\"" \
    > "$touch_log" 2>&1 &
  touch_helper=$!
  for _ in $(seq 1 60); do
    grep -q '^ready' "$touch_log" && break
    kill -0 "$touch_helper" 2>/dev/null || break
    sleep 1
  done
  if ! grep -q '^ready' "$touch_log"; then
    cat "$touch_log"
    die "the compositor never opened a touchscreen plugged in after login"
  fi
  if ! "$vm" test installed-atspi-apps.sh 'osk-search "/run/user/$(id -u)/tilo-touch"'; then
    cat "$touch_log"
    session_journal
    die "the on-screen keyboard did not type into a tapped field"
  fi
  wait "$touch_helper"
  cat "$touch_log"
  "$vm" keys esc
  "$vm" test native-atspi-smoke.sh keyboard-dismissed

  # Lock is the compositor's too: the Super+L route shows its protected password
  # field on the session bus. The chord comes from a virtual
  # keyboard plugged in for it, so a hot-plugged device's keys reach the
  # compositor as well.
  at 'the lock screen'
  "$vm" with-tests "printf '%s\\n' '$TILO_PASS' | sudo -S -p '' \"\$TILO_GUEST_TESTS/input-hotplug-check.sh\" uinput \"\$XDG_RUNTIME_DIR/tilo/input-state.json\""
  "$vm" test native-atspi-smoke.sh lock
  "$vm" type "$TILO_PASS"
  "$vm" keys ret
  "$vm" test native-atspi-smoke.sh unlocked
}

check_updates() {
  # The image's apps are installed packages: Notes updates from a registry,
  # launches as the new version, and rolls back.
  at "the image's app update and store"
  VM_KEYS="$vm" RUNNER="$vm ssh" "$repo/os/tests/booted_app_update.sh"
}

check_flatpak() {
  at 'a Flathub app through this desktop'
  VM_KEYS="$vm" RUNNER="$vm ssh" "$repo/os/tests/booted_flatpak_lifecycle.sh"
}

check_browser() {
  local page_log page_check page_url
  # Browser renders a page through its Chromium engine runtime: it opens through
  # the app palette's action, the page comes from a server in the guest, the
  # address arrives on the real keyboard, and the loaded page's title is read
  # back over AT-SPI.
  page_log="$TILO_RUN/browser-page.log"
  at "Browser's page"
  "$vm" test installed-atspi-apps.sh page > "$page_log" 2>&1 &
  page_check=$!
  page_url=""
  for _ in $(seq 1 240); do
    page_url="$(sed -n 's/^ready //p' "$page_log")"
    [ -n "$page_url" ] && break
    kill -0 "$page_check" 2>/dev/null || break
    sleep 1
  done
  if [ -z "$page_url" ]; then
    cat "$page_log"
    die "Browser never offered its address field"
  fi
  "$vm" keys ctrl-l
  "$vm" type "$page_url"
  "$vm" keys ret
  if ! wait "$page_check"; then
    cat "$page_log"
    session_journal
    die "Browser page check failed (see browser-page.log)"
  fi
  cat "$page_log"
}

# Super+T duplicates the active window. A single window gains a two-tab strip.
new_tab_check() {
  local app=$1 log check status=0
  at "Super+T in $app"
  log="$TILO_RUN/new-tab-$app.log"
  "$vm" test installed-atspi-apps.sh new-tab "$app" > "$log" 2>&1 &
  check=$!
  for _ in $(seq 1 180); do
    grep -q '^READY' "$log" && break
    kill -0 "$check" 2>/dev/null || break
    sleep 1
  done
  if ! grep -q '^READY' "$log"; then
    wait "$check" || true
    cat "$log"
    die "$app did not open for the Super+T check"
  fi
  "$vm" keys meta_l-t
  wait "$check" || status=$?
  cat "$log"
  if [ "$status" != 0 ]; then
    if grep -Fxq 'Closing original tab' "$log"; then
      die "Super+T in $app opened two tabs but closing the original failed"
    elif grep -Fxq 'Closing duplicate tab' "$log"; then
      die "Super+T in $app opened two tabs but closing the duplicate failed"
    fi
    die "Super+T in $app did not produce two matching tabs"
  fi
}

start_call() {
  at "starting a call from search"
  # A new private workspace has no call card. The workspace action is still in search.
  "$vm" test installed-atspi-apps.sh 'action "Start a call" Chat --expect "Leave call"'
}

if [[ -n $focus ]]; then
  # A cancelled password prompt must leave the next confirmation usable.
  if [[ $focus == --notes-only || $focus == --history-only ]]; then
    "$vm" test native-atspi-smoke.sh auth
  fi
  if [[ $focus == --browser-only ]]; then
    check_browser
    new_tab_check Browser
  elif [[ $focus == --call-only ]]; then
    start_call
  elif [[ $focus == --flatpak-only ]]; then
    check_flatpak
  else
    admin_actions
  fi
  if [[ $focus == --notes-only ]]; then
    create_and_save_note
    edit_notes
  elif [[ $focus == --updates-only || $focus == --store-only ]]; then
    check_updates
    if [[ $focus == --store-only ]]; then
      check_flatpak
    fi
  elif [[ $focus == --input-only ]]; then
    check_input
  elif [[ $focus == --history-only ]]; then
    long_note_history
    check_startup
  fi
  note "the installed desktop check passed ($focus)"
  exit 0
fi

# A desktop that reached its first session can still be degraded. No unit may
# have failed by now, and the rollback confirmation (which refuses to confirm
# a degraded generation) must have run and succeeded. Before the app checks,
# so none of them can mask it.
at 'the boot units after the first session'
"$vm" ssh "printf '%s\n' '$TILO_PASS' | sudo -S -p '' /usr/libexec/tilo/boot-units-check.sh"

# Containerfile.dev unseals the kernel. The encrypted installer cycle
# checks the sealed repair image on the actual installation.
at 'the development kernel and initrd on the boot disk'
"$vm" ssh "printf '%s\n' '$TILO_PASS' | sudo -S -p '' /usr/libexec/tilo-recovery-boot-check --dev-split-boot"

# The compositor presented this login's first-use flow on the presenter its
# GPU allows, within budget. The guest renders with Mesa software Vulkan, so
# the budgets are a software renderer's; an emulated CPU only proves the
# contract.
if [ "$kvm" = 1 ]; then
  render_budgets='--render-budget-ms 1000 --frame-work-budget-ms 100'
else
  render_budgets='--render-budget-ms 10000 --frame-work-budget-ms 2000'
fi
"$vm" ssh "/usr/libexec/tilo-session-report --render-check $render_budgets"

at 'the device services the session uses'
"$vm" test projection-boot-check.sh
# Another of the person's devices can use this one's camera, microphone,
# scanner and game controller: the virtual camera exists from boot and the
# session may write into it and create a virtual pad.
"$vm" test remote-use-boot-check.sh
# H.264 decode names the element the image really chose. Reported, not guarding:
# the clip it decodes is written by an encoder only the opt-in codec pack
# carries, so a stock guest has no subject and the check fails saying so. Run
# it on a board whose SoC has a codec block with --require-hardware.
if "$vm" test h264-boot-check.py; then
  note 'H.264 decode named the element the image chose'
else
  note 'H.264 decode could not be observed (reported, not guarding)'
fi
# AirPlay encrypted-media acceptance: phase-bounded deadlines on the shipped
# script. Its failure is reported and does not fail the desktop check;
# OpenH264 arrives via the opt-in codec pack.
if "$vm" ssh /usr/libexec/tilo/airplay-encrypted-session-test.sh; then
  note 'AirPlay encrypted-session acceptance passed'
else
  note 'AirPlay encrypted-session acceptance failed (reported, not guarding)'
fi
# Check Network in the signed Settings scenario's window. Launching Settings
# a second time can raise the first window without opening another.
at 'the installed apps'
"$vm" test collaborative-files-image-contract.sh runtime --include-others --settings-network
# The empty workspace's cards perform what they name.
"$vm" test installed-atspi-apps.sh card Notes Notes
"$vm" test installed-atspi-apps.sh 'card Tasks Tasks --expect "New task"'
"$vm" test installed-atspi-apps.sh 'card "Connect an agent" Console --expect "Set up your agent"'
start_call

check_browser

new_tab_check Files
new_tab_check Browser
at 'the desktop chrome'
"$vm" test native-atspi-smoke.sh desktop
# Quick Settings reaches the system: the power profile changed there reads
# back from the daemon.
"$vm" test native-atspi-smoke.sh quick-settings
# The system authentication sheet is the compositor's: a real polkit request
# reaches an external reader as a dialog with password text it can focus,
# type into and cancel.
"$vm" test native-atspi-smoke.sh auth
# The greetd login left the display manager's SELinux domain: the session runs
# as the user, in its logind scope and app scopes, with no home access denied
# in its first minute.
at "the session's context"
"$vm" test session-context-check.sh
admin_actions

create_and_save_note
edit_notes

long_note_history

# The windows opened above logged the GPU adapter they render on: on a virgl
# boot none fell back to a CPU rasterizer.
at "the windows' GPU adapter"
"$vm" ssh "$(python3 "$repo/scripts/vm-acceptance/gpu_check.py" --probe)" \
  | python3 "$repo/scripts/vm-acceptance/gpu_check.py"

check_startup

check_input

# What makes the disk a dev VM: its status step answers, on this
# architecture, built on the image it names.
at "the dev VM's status"
"$dev_dir/check-dev-vm.sh" --arch "$arch" ${base_digest:+--base-digest "$base_digest"}
check_updates

check_flatpak
printf 'PASS\n' > "$out/verdict.txt"
note "the installed desktop passed"
