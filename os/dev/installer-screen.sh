#!/usr/bin/env bash
# Screen observations shared by the graphical and USB-free installer cycles.
# Callers set vm, run (the current VM directory) and out (the evidence directory).
shot_ocr() {
  local name="$1"
  local image="$run/$name.png" text_file="$out/$name.txt"
  # A failed monitor command must never make a previous unlock prompt
  # readable again. vm.sh converts the monitor's PPM into the PNG.
  rm -f -- "$run/$name.ppm" "$image" "$text_file" || return 1
  "$vm" shot "$name" >/dev/null || return 1
  [ -s "$image" ] || return 1
  local text
  text="$(tesseract "$image" stdout 2>/dev/null)" || return 1
  # Tesseract sometimes drops light text on a selected row in a dark
  # window. Read the same frame with reversed contrast for app checks.
  # Keep each reading separate so a match cannot span the two passes.
  if [[ ${2:-} == stop-at-view-error ]] && ! grep -Eqi "$3" <<< "${text//$'\n'/ }" &&
    command -v convert >/dev/null; then
    local contrast
    contrast="$(convert "$image" -colorspace gray -negate png:- |
      tesseract stdin stdout --psm 11 2>/dev/null)" || return 1
    text+=$'\n---\n'"$contrast"
  fi
  printf '%s' "$text" > "$text_file" || return 1
  printf '%s\n' "$image"
}

# OCR text with line breaks folded, so a pattern may span wrapped lines.
ocr_flat() { tr '\n' ' ' < "$1" | tr -s '[:space:]' ' '; }

# Only the disk prompt owns this input. A backup form also says
# "passphrase" and the firmware menu can still accept keystrokes.
disk_prompt() {
  ocr_flat "$1" | grep -Eqi 'Unlock Tilo|enter passphrase for disk'
}

# The session greeter reports keyboard focus. Before the volume opens the
# initramfs owns the screen and has no console. Only the completed account
# can use this path, never a failed monitor query or a second disk prompt.
screen_matches() {
  case "$1" in
    @terminal)
      # Only the first OCR pass preserves rows. The sparse contrast pass
      # can put the desktop strip's app name on a line of its own while
      # the Terminal view is still blank.
      sed '/^---$/,$d' "$out/observe.txt" |
        grep -Eqi '^[[:space:]]*Terminal([[:space:]]|$)' ;;
    @greeter|@signin)
      if [[ $2 == closed ]]; then
        [[ $1 == @signin && $3 == 0 ]] &&
          python3 -I "$dev_dir/boot_screen.py" 'Cycle User' "$TILO_USER" < "$out/observe.txt"
      else
        "$vm" greeter-ready
      fi ;;
    *) ocr_flat "$out/observe.txt" | grep -Eqi "$1" ;;
  esac
}

wait_screen() {
  local unlock="${5:-}" sent=0 port="" last_port=""
  local mode="${6:-}"
  if [[ $mode == after-signin ]]; then mode=stop-at-view-error; fi
  local saved="$1" pattern="$2" attempts="${3:-60}" delay="${4:-5}" image i
  for i in $(seq 1 "$attempts"); do
    if image="$(shot_ocr observe "$mode" "$pattern" 2>"$out/$saved-shot.txt")"; then
      # A key prompt must never expose a vault payload. Keep no frame
      # or transcript if an older image shows the raw fields again.
      if grep -Eqi '(salt|plain|sealed)[[:space:]]+[[:xdigit:]]{16,}' "$out/observe.txt"; then
        rm -f -- "$image" "$out/observe.txt"
        printf 'Withheld a vault field while waiting for %s\n' "$saved" >&2
        return 1
      fi
      # Only after submitting the installed account. A refusal must not
      # trigger a second login through the diagnostic console.
      if [[ ${6:-} == after-signin ]] &&
        [[ $(python3 -I "$dev_dir/boot_screen.py" --classify < "$out/observe.txt") == signin-note ]]; then
        cp -f "$image" "$out/$saved-signin-error.png"
        cp -f "$out/observe.txt" "$out/$saved-signin-error.txt"
        return 2
      fi
      # A failed view still has its app's title. Check the error before
      # accepting the title or sending any keystrokes to the broken view.
      if [[ $mode == stop-at-view-error ]] &&
        ocr_flat "$out/observe.txt" | grep -Eqi \
          -e "This couldn(’|')?t be shown|the other side closed the connection|This app stopped responding|This app could not be opened|The shell couldn(’|')?t start" \
          -e 'not found: the action of event|guest could not be started: payload'; then
        cp -f "$image" "$out/$saved-view-error.png"
        cp -f "$out/observe.txt" "$out/$saved-view-error.txt"
        printf 'App view failed while waiting for %s\n' "$saved" >&2
        return 1
      fi
      if [[ $pattern == @greeter || $pattern == @signin ]]; then
        port="$("$vm" console-port 2>/dev/null || true)"
        if [[ $port != "$last_port" ]]; then
          printf 'Guest console %s while waiting for %s\n' "${port:-unknown}" "$saved" >&2
          last_port=$port
        fi
      fi
      if screen_matches "$pattern" "$port" "$sent"; then
        cp -f "$image" "$out/$saved.png" || return 1
        cp -f "$out/observe.txt" "$out/$saved.txt" || return 1
        rm -f -- "$out/$saved-shot.txt"
        if [[ $pattern == @signin ]]; then
          if [[ $port == closed ]]; then echo boot-signin; else echo greeter; fi
        fi
        return 0
      fi
      # After a submitted login, a new interactive greeter means the
      # session ended. Allow the original greeter time to relinquish input.
      if [[ $mode == stop-at-greeter ]] && (( i >= 8 && i % 8 == 0 )); then
        if "$vm" greeter-ready >/dev/null 2>&1; then
          printf 'Sign-in returned while waiting for %s\n' "$saved" >&2
          break
        fi
        if ocr_flat "$out/observe.txt" | grep -Eqi 'Start[[:space:]]+something|Strip[[:space:]]*1.*Every[[:space:]]*app'; then
          printf 'Desktop opened before %s\n' "$saved" >&2
          break
        fi
      fi
      if [ -n "$unlock" ] && [ "$sent" -eq 0 ] && disk_prompt "$out/observe.txt"; then
        printf '%s' "$unlock" | "$vm" type - || return 1
        "$vm" keys ret || return 1
        sent=1
      fi
    fi
    if (( i == 1 || i % 10 == 0 )); then
      printf 'Waiting for %s (%s/%s), unlock sent=%s\n' "$saved" "$i" "$attempts" "$sent" >&2
    fi
    "$vm" status | grep -q '^running' || return 1
    sleep "$delay"
  done
  [ ! -f "$run/observe.png" ] || cp -f "$run/observe.png" "$out/$saved-timeout.png"
  [ ! -f "$out/observe.txt" ] || cp -f "$out/observe.txt" "$out/$saved-timeout.txt"
  return 1
}

# A later boot must require account authentication even if first-run setup
# was interrupted. vm.sh checks that the greeter accepts input before typing.
unlock_target_to_greeter() {
  wait_screen "$2" @greeter 120 2 "$1"
}
