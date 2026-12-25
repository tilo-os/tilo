#!/usr/bin/env bash
# First login and recovery checks shared by live media and USB-free installs.
# shellcheck source=os/dev/installer-screen.sh
source "$(dirname "${BASH_SOURCE[0]}")/installer-screen.sh"

# Only fixed stage names reach the log. Keep cumulative times even when the
# guest never reaches the next screen or the worker buffers the job output.
cycle_step() {
  local line
  printf -v line 'installer-cycle elapsed=%ss step=%s' "$SECONDS" "$1"
  printf '%s\n' "$line" >&2
  printf '%s\n' "$line" >> "$out/cycle-timing.txt"
}

# Classify only the reclaim service's markers. Serial lines can also contain
# credentials. A later timer attempt can finish an incomplete resize.
reclaim_state() {
  LC_ALL=C awk '
    BEGIN { state = "silent" }
    { gsub(/[\000\r]/, "") }
    /tilo-staging-reclaim: done$/ { state = "done"; exit }
    /tilo-staging-reclaim: refused:/ { state = "refused"; exit }
    /tilo-staging-reclaim: unexpected failure:/ { state = "failed"; exit }
    /tilo-staging-reclaim: waiting for the first user session/ { state = "waiting-for-session" }
    /tilo-staging-reclaim: incomplete:/ { state = "retrying" }
    /tilo-staging-reclaim: (deleted the |grew the |returned the )/ { state = "reclaiming" }
    END { print state }
  '
}

scrub_artifact_secrets() {
  local file leaked=0
  while IFS= read -r -d '' file; do
    if LC_ALL=C grep -aEqi \
      '::tilo-recovery-key::|RECOVERY KEY.*(write|save|off-device)|[bcdfghjkmnpqrstvwxyz]{8}(-[bcdfghjkmnpqrstvwxyz]{8}){7}' \
      "$file"; then
      : > "$file"
      leaked=1
    fi
  done < <(find "$out" -type f ! -name artifact-secret-redaction.txt -print0)
  if [ "$leaked" -ne 0 ]; then
    printf 'A diagnostic containing recovery material was withheld.\n' \
      > "$out/artifact-secret-redaction.txt"
    return 1
  fi
}

# The serial console mixes journal messages with terminal output. Emit only
# labels we supply, even when a path or a key appears on the same line.
session_failure_labels() {
  LC_ALL=C awk '
    { line = tolower($0) }
    $1 ~ /^(tilo-ush|ush|bash)$/ && $3 ~ /^pts\/[0-9]+$/ {
      print "shell attached to terminal"
      if ($1 == "bash") print "interactive shell started"
      if ($4 ~ /n_tty_read|tty_read/) print "shell waiting for input"
      if ($4 ~ /unix_stream|sock_recv/) print "shell waiting on socket"
      if ($4 ~ /futex/) print "shell waiting on lock"
      if ($4 ~ /do_wait|wait4/) print "shell waiting on child"
      if ($4 ~ /pipe_read/) print "shell waiting on pipe"
      if ($2 ~ /^T/) print "shell stopped"
      if ($2 ~ /[+]/) print "shell foreground"
    }
    line ~ /console-ready/ { print "console ready" }
    line ~ /^desktop-started/ { print "desktop started" }
    line ~ /^backup-published/ { print "backup published" }
    line ~ /^backup-waiting/ { print "backup waiting" }
    line ~ /setup step was not kept/ { print "setup write failed" }
    line ~ /tilo-flight-entry-v1 end=/ { print "desktop exited" }
    line ~ /started with no shell link/ { print "sign-in connection missing" }
    line ~ /linked to this computer.s service to found/ { print "founding link accepted" }
    line ~ /linked to this computer.s service as/ { print "person link accepted" }
    line ~ /the link this computer.s service gave this session/ { print "sign-in connection failed" }
    line ~ /only the session this computer signed in/ { print "founding request denied" }
    line ~ /refused the shell.s link/ { print "shell link refused" }
    line ~ /identity did not verify/ { print "identity refused" }
    line ~ /identity needs (its owner|recovery)/ { print "identity recovery" }
    line ~ /no identity store/ { print "store missing" }
    line ~ /device service isn.t running|connection refused|native[.]sock/ { print "daemon connection" }
    line ~ /did not answer|timed out|broken pipe/ { print "daemon communication" }
    line ~ /permission denied|not permitted|not authorized|not allowed/ { print "permission denied" }
    line ~ /no such file or directory|failed to open/ { print "file unavailable" }
    line ~ /not accessible|not usable|private regular file/ { print "store inaccessible" }
    line ~ /do(es)? not match/ { print "mismatch" }
    line ~ /device-private/ { print "device key path" }
    line ~ /user-identity/ { print "identity path" }
    line ~ /secret service|keyring/ { print "keyring" }
    line ~ /panicked at|core dumped/ { print "crash" }
    line ~ /error while loading shared libraries|undefined symbol|symbol lookup error/ { print "loader error" }
    line ~ /bad system call|sigsys|seccomp.*denied/ { print "system call denied" }
    line ~ /sigsegv|segmentation fault/ { print "segmentation fault" }
    line ~ /out of memory|oom-kill/ { print "memory exhausted" }
    line ~ /other side closed the connection/ { print "view disconnected" }
    line ~ /so[.]tilo[.]terminal/ && line ~ /did not start/ { print "terminal launch failed" }
    line ~ /so[.]tilo[.]terminal/ && line ~ /permission denied|not permitted/ { print "terminal permission denied" }
    line ~ /engine is missing from this device/ { print "app engine missing" }
    # The supervisor can import on demand even if the background import did not run.
    line ~ /ush: no default runtime to import/ {
      print "shell preload skipped"
      if (line ~ /default environment cannot be read/) print "shell environment unreadable"
      if (line ~ /this device holds none/) print "shell runtime missing"
    }
    line ~ /ush run: .*preparing this environment/ { print "shell runtime import started" }
    line ~ /ush: .*guest could not be set up/ { print "shell guest setup failed" }
    line ~ /ush: importing the default runtime failed|ush: could not start the runtime import/ { print "shell preload failed" }
    line ~ /so[.]tilo[.]terminal|tilolang[-_]process/ {
      if (line ~ /operation not permitted/) print "app operation denied"
      if (line ~ /permission denied/) print "app access denied"
      if (line ~ /connection reset by peer/) print "app connection reset"
      if (line ~ /connection refused/) print "app connection refused"
      if (line ~ /exited with (status|code)|exit status/) print "app process exited"
    }
    line ~ /ush: .*host opened no shell/ { print "shell launch failed" }
    line ~ /openterminal/ && line ~ /refused|denied/ { print "terminal action refused" }
    line ~ /authentication failure/ { print "authentication failure" }
    line ~ /session opened/ { print "session opened" }
    line ~ /session closed/ { print "session closed" }
    line ~ /failed to start|main process exited/ { print "service failure" }
  ' | sort -u
}

# Prove the upload boundary rejects the backend marker and the recovery-key
# shape before any VM work begins.
prove_secret_scrubber() {
  local marker="$out/.artifact-marker.txt" example="$out/.artifact-shape.txt"
  printf '%s\n' '::tilo-recovery-key::artifact-canary' > "$marker"
  printf '%s\n' 'bbbbbbbb-cccccccc-dddddddd-ffffffff-gggggggg-hhhhhhhh-jjjjjjjj-kkkkkkkk' > "$example"
  local labels
  labels=$(printf '%s\n' "identity did not verify: $(cat "$marker")" \
    "path=/home/canary: Permission denied" "account=canary" \
    "canary: undefined symbol: private_name" \
    "ush: the workspace host opened no shell reason=refused: Test openTerminal $(cat "$marker")" \
    "an instance did not start app=so.tilo.terminal /home/canary" \
    "ush: no default runtime to import ahead of its first use why=the default environment cannot be read: /home/canary" \
    "tilolang-process: Operation not permitted $(cat "$marker")" \
    "so.tilo.terminal: Connection reset by peer /home/canary" \
    "bash S+ pts/4 n_tty_read" "tilo-ush S+ pts/1 unix_stream_read_generic" "ush T pts/2" "tilo-ush Ss ?" "private_process S+ pts/1" \
    "so.tilo.terminal started" "unrelated permission denied" | session_failure_labels)
  [[ $labels == $'app connection reset\napp operation denied\nidentity refused\ninteractive shell started\nloader error\npermission denied\nshell attached to terminal\nshell environment unreadable\nshell foreground\nshell launch failed\nshell preload skipped\nshell stopped\nshell waiting for input\nshell waiting on socket\nterminal action refused\nterminal launch failed' ]] \
    || die "unexpected serial diagnostic labels"
  if scrub_artifact_secrets; then
    die "artifact secret scrubber accepted its canaries"
  fi
  [[ ! -s $marker && ! -s $example ]] || die "artifact secret scrubber kept a canary"
  rm -f -- "$marker" "$example" "$out/artifact-secret-redaction.txt"
}

# The installed desktop's one-time greetd session has already founded
# the identity. Continue from the backup choice without creating another.
complete_first_login() {
  local prefix="$1"
  # Check the workspace actions themselves. The greeting depends on the
  # identity and can change when resuming setup after a restart.
  local media='Play more video and audio formats'
  local ready='Connect your accounts.*Get help from Assistant'
  # Later is the final action. Leave backup for later on this disposable machine.
  "$vm" keys tab tab tab tab ret
  wait_screen "$prefix-after-backup" "$media|$ready" 60 2 \
    || die "Later did not advance past the backup choice"
  if ocr_flat "$out/$prefix-after-backup.txt" | grep -Eqi "$media"; then
    # Escape explicitly declines the optional download, whatever has focus.
    "$vm" keys esc
  fi
  wait_screen "$prefix-oobe-ready" "$ready" 60 2 \
    || die "setup did not reach the workspace choices"
  # Return goes directly to the desktop. Take a tour immediately precedes
  # it, and each tour page puts focus on the way forward.
  "$vm" keys shift-tab ret
  wait_screen "$prefix-tour-move" 'Everything[[:space:]]+is[[:space:]]+close[[:space:]]+at[[:space:]]+hand' 60 2 \
    || die "desktop tutorial did not open its navigation page"
  "$vm" keys ret
  wait_screen "$prefix-tour-arrange" 'A[[:space:]]+place[[:space:]]+for[[:space:]]+each[[:space:]]+kind[[:space:]]+of[[:space:]]+work' 60 2 \
    || die "desktop tutorial did not advance to its organisation page"
  "$vm" keys ret
  wait_screen "$prefix-tour-share" 'Sharing[[:space:]]+stays[[:space:]]+deliberate' 60 2 \
    || die "desktop tutorial did not advance to its collaboration page"
  "$vm" keys ret
  # OCR sometimes omits the large heading. The first task also identifies this page.
  wait_screen "$prefix-tour-start" 'Your first five minutes|Name the workspace' 60 2 \
    || die "desktop tutorial did not advance to its first-steps page"
  "$vm" keys ret
  sleep 8
}

# Query only after a failure, as the installed user. Record fixed diagnostic
# labels, never the serial transcript, raw journal, file names or key material.
session_failure() {
  local name=$1
  local inspect
  inspect='echo console-ready; '
  inspect+='test -s "/run/user/$(id -u)/tilo-session/desktop-ready" && echo desktop-started; '
  inspect+='for part in published waiting; do grep -q identity-ready "$HOME/.config/tilo/settings-$part.json" 2>/dev/null && echo "backup-$part"; done; '
  # Only fixed labels from these process states survive session_failure_labels.
  # No command lines, environment variables or terminal contents.
  inspect+='ps -u "$(id -u)" -o comm=,stat=,tty=,wchan:32=; '
  # Desktop startup can bury the launch error long before OCR times out.
  # Keep the serial request bounded even when an app floods its stderr.
  inspect+='pattern="tilo-session:|only the session this computer signed in|so[.]tilo[.]terminal|tilolang[-_]process|instance did not start|engine is missing|openTerminal|ush: |ush run: "; '
  inspect+='grep -aiE "$pattern" ~/.local/state/tilo/session-logs/latest.log | tail -c 8192; echo; '
  inspect+='journalctl -b -o cat --no-pager _UID=$(id -u) --grep="$pattern" -n 30 | tail -c 8192; echo; '
  inspect+='tail -c 12000 ~/.local/state/tilo/session-logs/latest.log; '
  inspect+='journalctl -b -n 100 -o cat --no-pager _UID=$(id -u); '
  inspect+='journalctl -b -n 100 --no-pager -o cat -u greetd -u tilo-runtime -u tilo-device-key-init'
  queried_session=yes
  printf '%s' "$TILO_PASS" | python3 "$dev_dir/serial-console.py" "$run/serial.sock" --log /dev/null \
    --login-stdin "$TILO_USER" --timeout 45 --deadline 60 \
    --run "$inspect" \
    2>/dev/null | session_failure_labels > "$out/$name.txt" \
    || echo "serial diagnostic unavailable" >> "$out/$name.txt"
  cat "$out/$name.txt" >&2
}

# Use the failure-only console path after setup too. Never proceed to
# typing commands or addresses when only the window title survived.
wait_app_screen() {
  if ! wait_screen "$@" "" stop-at-view-error; then
    session_failure "$1-problem"
    return 1
  fi
}

# A completed installation can unlock at boot or reach the desktop greeter.
# Only enter the password for the account that setup just created.
sign_in_after_reboot() {
  local signin target_reboot_greeter_seen
  signin="$(wait_screen "$1" @signin 120 2 "$TILO_PASS")" \
    || die "the installed account did not reach sign-in after reboot"
  target_reboot_greeter_seen="$(date +%s)"
  printf 'cold_reboot_to_greeter_seconds=%s\n' \
    "$((target_reboot_greeter_seen - $3))" >> "$out/boot-timing.txt"
  case "$signin" in
    boot-signin)
      printf '%s' "$TILO_PASS" | "$vm" type -
      "$vm" keys ret ;;
    greeter) "$vm" login --passcode-only ;;
    *) die "unknown sign-in screen after reboot" ;;
  esac
  # OCR can join "Strip 1" or lose the number. The shell also names the
  # active person next to Showing Strips. Capture a timeout before idle lock
  # replaces the desktop.
  wait_screen "$2" \
    'Start[[:space:]]+something|Strip[[:space:]]*1|Showing[[:space:]]*Strips[[:space:]]+Cycle[[:space:]]*User' \
    60 2 "" after-signin || {
      if [[ $? == 2 ]]; then
        die "the installed system rejected sign-in after reboot"
      fi
      session_failure "$2-problem"
      die "the desktop was not observed after sign-in"
    }
}

# Open Browser as a person would. "Browser" alone also appears under the
# Bookmarks action while Books is selected. The app row pairs it with its
# category, sometimes with digits where OCR saw the globe icon.
check_browser() {
  "$vm" keys meta_l-spc
  # Restoring the desktop can delay the picker long enough that a timed
  # key sequence goes to Terminal. Wait for the unfiltered app list.
  wait_app_screen 16-app-picker 'All apps|App Store|Authenticator' 20 1 \
    || die "the app picker did not open"
  "$vm" type browser
  wait_app_screen 16-browser-picker 'Browser[[:space:][:digit:]]+Network' 15 1 \
    || die "the app picker did not show the Browser application"
  "$vm" keys ret
  # Some themes leave only the new-page instructions legible to OCR.
  wait_app_screen 17-browser-open \
    'Address and search|Enter a web address or search above' 30 2 \
    || die "installed Browser did not launch into the desktop session"
  # The first paint can still be the window opening. Let the address
  # shortcut reach the new page before sending the URL over the keyboard.
  "$vm" keys ctrl-l
  wait_app_screen 17-browser-address 'Enter a web address or search above' 15 1 \
    || die "Browser did not finish opening the new page"
  "$vm" type "$1"
  "$vm" keys ret
  # Only the served page can supply this text. A window title cannot pass.
  wait_app_screen 18-browser-offline 'Tilo[[:space:]]+browser[[:space:]]+offline[[:space:]]+ready' 30 2 \
    || die "installed Browser did not render the local offline acceptance page"
}
