#!/usr/bin/env bash
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
common="$repo/os/dev/_common.sh"
vm="$repo/os/dev/vm.sh"
generation="$repo/os/dev/next-generation.sh"
installer_cycle="$repo/os/dev/test-installer-cycle.sh"

fail=0
ok() { printf 'ok    %s\n' "$*"; }
bad() { printf 'FAIL  %s\n' "$*" >&2; fail=1; }

# The QEMU command line itself (machines, accelerators, devices, firmware
# selection and its refusals) is tilo-vm's (`tilo-vm qemu`), tested there.
# vm.sh hands it these settings.
if grep -Fq 'tilo_vm qemu boot "${flags[@]}"' "$vm" \
  && grep -Fq 'tilo_vm qemu firmware "${QEMU_FLAGS[@]}"' "$vm" \
  && grep -Fq -- '--arch "$TILO_VM_ARCH" --qemu "$TILO_QEMU_SYSTEM"' "$common" \
  && grep -Fq -- '--accel "$TILO_ACCEL"' "$common" \
  && grep -Fq -- '--keys "$TILO_SECBOOT_KEYS" --tpm-dir "$TILO_TPM_DIR"' "$common" \
  && grep -Fq '[ -z "$TILO_VM_CYCLE" ] || QEMU_FLAGS+=(--keep-vars)' "$common"; then
  ok 'vm.sh boots through tilo-vm qemu with the selected architecture, accelerator, keys and TPM'
else
  bad 'vm.sh builds its own QEMU command line or drops a machine setting'
fi

# ARM guests get a software TPM on the virt machine's sysbus interface for
# what is not PCR-bound (the TPM-and-secret sign-in wrapper). No AAVMF build
# is taken to measure, and its Secure Boot key stores stay refused.
tilo_vm_qemu="$repo/tools/tilo-vm/src/qemu"
if grep -Fq 'Arch::Aarch64 => "tpm-tis-device,tpmdev=tpm0".into()' "$tilo_vm_qemu/swtpm.rs" \
  && grep -Fq 'so only what is not PCR-bound is tested' "$tilo_vm_qemu/firmware.rs" \
  && grep -Fq 'aarch64 VM Secure Boot key stores are not verified yet' "$tilo_vm_qemu/firmware.rs" \
  && ! grep -Fq 'no verified measured-AAVMF profile' "$tilo_vm_qemu/firmware.rs"; then
  ok 'ARM guests boot with an unmeasured software TPM and no Secure Boot key store'
else
  bad 'ARM guests refuse the software TPM or claim measured boot or Secure Boot keys'
fi

if grep -Fq 'TILO_VM_CYCLE=' "$common" \
  && grep -Fq '$TILO_CYCLE_DIR/installer-work.qcow2' "$common" \
  && grep -Fq '$TILO_CYCLE_DIR/target.qcow2' "$common" \
  && grep -Fq '/tilo-vm-$TILO_VM_CYCLE' "$common" \
  && grep -Fq 'TILO_TPM_DIR="${TILO_TPM_DIR:-$TILO_RUN/tpm}"' "$common" \
  && grep -Fq 'cmd_init_cycle()' "$vm" \
  && grep -Fq 'refusing to clear non-cycle runtime' "$vm" \
  && grep -Fq '|| rm -r "$TILO_CYCLE_DIR"' "$vm"; then
  ok 'named cycles isolate overlay, target, firmware runtime and TPM state'
else
  bad 'mutable release-VM state is not scoped to one named cycle'
fi

if grep -Fq 'cmd_pointer()' "$vm" \
  && grep -Fq '{"type":"abs","data":{"axis":"x","value":' "$vm" \
  && grep -Fq '{"type":"btn","data":{"down":true,"button":' "$vm" \
  && grep -Fq '{"type":"btn","data":{"down":false,"button":' "$vm" \
  && grep -Fq 'pointer coordinate ($x,$y) is outside' "$vm"; then
  ok 'VM interaction helper maps guest pixels to the absolute tablet and releases clicks'
else
  bad 'VM interaction helper can leave buttons held or inject coordinates outside the guest mode'
fi

if grep -Fq 'cmd_wait_greeter_return()' "$vm" \
  && grep -Fq '! busctl --user status org.freedesktop.impl.portal.desktop.tilo' "$vm" \
  && grep -Fq 'systemctl is-active --quiet greetd.service' "$vm" \
  && grep -Fq 'cmd_shutdown()' "$vm" \
  && grep -Fq "sudo -S -p '' systemctl poweroff" "$vm" \
  && grep -Fq 'guest did not power off' "$vm"; then
  ok 'VM helpers prove UI logout returned to greetd and bound clean guest shutdown'
else
  bad 'VM lifecycle helpers cannot distinguish logout, crash, and forced VM termination'
fi

if grep -Fq -- '--display "$mode" --ssh-port "$TILO_SSH_PORT" --console' "$vm" \
  && [ "$(grep -Fc 'start_vm "$mode"' "$vm")" -eq 3 ] \
  && grep -Fq 'check greeter /accepts_input' "$vm" \
  && grep -Fq 'if [ "$s" = "-" ]; then IFS= read -r s || true; fi' "$vm" \
  && ! grep -Fq 'org.tilo.console.0' "$repo/os/Containerfile.installer"; then
  ok 'the installer, target and disk boots attach the console port, login waits for the greeter to accept input, and secrets can be typed from stdin'
else
  bad 'a boot lacks the console channel, login can type before the greeter accepts input, or unlock secrets must travel on argv'
fi

# Three ways attach the target: the installer's blank target, a boot's first --attach (which names
# it through id and serial variables), and boot-target. Each must name the same id and serial.
target_pairs=$(grep -Fc 'id=tilo-install-target,serial=tilo-install-target' "$vm" || true)
target_attach=$(grep -Fc 'then id=tilo-install-target; serial=tilo-install-target' "$vm" || true)
[ $((target_pairs + target_attach)) -ge 3 ] \
  && ok 'the target keeps one stable serial through attach, install and reboot' \
  || bad 'the target disk serial changes across the install cycle'

# The driver must still exercise these paths. Check their behaviour below
# with a simulated display, including a stale result before Browser is ready.
grep -Fq 'python3 -m http.server "$browser_fixture_port"' "$installer_cycle" \
  && grep -Fq 'check_browser "$browser_fixture_url"' "$installer_cycle" \
  && grep -Fq 'cp -f "$out/target-observe.txt" "$out/07-first-boot-oobe.txt"' "$installer_cycle" \
  && grep -Fq 'die "first installed boot did not reach direct OOBE"' "$installer_cycle" \
  && grep -Fq 'OOBE did not resume after an interrupted first boot' "$installer_cycle" \
  && grep -Fq 'complete_first_login 11' "$installer_cycle" \
  || bad 'the installed desktop skips first login or the offline page'

if grep -Fq -- '--software-tpm) software_tpm=1' "$installer_cycle" \
  && grep -Fq 'TILO_SECBOOT_KEYS=/path/to/pre-enrolled-vars' "$installer_cycle" \
  && grep -Fq 'Microsoft-only store do not trust the owner-signed UKI' "$installer_cycle" \
  && grep -Fq 'TILO_INSTALLER_CYCLE_PIN:-804927' "$installer_cycle" \
  && grep -Fq '"$vm" boot-installer "$display_arg" --tpm' "$installer_cycle" \
  && grep -Fq '"$vm" boot-target "$display_arg" --tpm' "$installer_cycle" \
  && grep -Fq 'did not pass verified-boot preflight' "$installer_cycle"; then
  ok 'software-TPM graphical cycle is opt-in and fails closed without verified boot'
else
  bad 'software-TPM graphical cycle can claim a PIN path from an unverified boot'
fi

if ! grep -Eq 'list-tags .*--creds|--creds .*list-tags' "$generation" \
  && grep -Fq 'REGISTRY_AUTH_FILE="$auth" skopeo list-tags' "$generation" \
  && grep -Fq 'run --rm --interactive' "$generation" \
  && grep -Fq 'cat > "$REGISTRY_AUTH_FILE"' "$generation" \
  && ! grep -Eq 'skopeo list-tags .*2>&1' "$generation" \
  && grep -Fq "printf '{\"auths\":{\"%s\":{\"auth\":\"%s\"}}}" "$generation" \
  && grep -Fq 'chmod 0600 "$auth"' "$generation"; then
  ok 'registry tokens use a temporary protected auth file, never process argv'
else
  bad 'generation lookup can expose registry credentials in process argv'
fi

for script in "$common" "$vm" "$generation" "$installer_cycle" "$repo/os/dev/"{assert-native-arch,installer-cycle-lib,installer-screen}.sh; do
  bash -n "$script" || bad "invalid shell syntax in $script"
done

tmp="$(mktemp -d)"
cleanup() { rm -r "$tmp"; }
trap cleanup EXIT
mkdir "$tmp/bin"

# Only the guest and OCR are simulated. Drive the same screen waits as the VM.
(
  source "$repo/os/dev/installer-cycle-lib.sh"
  run="$tmp/guest"; out="$tmp/evidence"; vm=guest
  mkdir "$run" "$out"
  sleep() { :; }
  # Only the contrast pass sees the highlighted row.
  convert() { cat "$1"; }
  tesseract() {
    if [[ $1 == stdin ]]; then cat; else grep -v Network "$1"; fi
  }
  die() { echo "$*" >&2; exit 1; }
  session_failure() { echo "stopped at $1" >&2; }
  guest() {
    case "$1" in
      status) echo running ;;
      shot)
        cp "$run/display" "$run/$2.png"
        # During restore Terminal can still own the keyboard.
        if grep -qx 'Opening picker' "$run/display"; then
          printf 'All apps\n' > "$run/display"
        fi
        # The first frame still has Books selected. The next has Browser.
        if grep -q Bookmarks "$run/display"; then
          printf 'Apps\n00 Browser\n99 Network\n' > "$run/display"
        fi ;;
      keys|type)
        local expected frame
        IFS='|' read -r expected frame || die "unexpected input: $*"
        [ "$*" = "$expected" ] || die "expected $expected, got $*"
        printf '%b\n' "$frame" > "$run/display" ;;
      *) die "unexpected guest command $1" ;;
    esac
  }
  for greeting in 'Make Tilo yours' 'Welcome back'; do
    complete_first_login 11 <<TOUR
keys tab tab tab tab ret|Play more video and audio formats
keys esc|$greeting\nConnect your accounts\nMail, calendars and storage\nGet help from Assistant
keys shift-tab ret|Everything is close at hand
keys ret|A place for each kind of work
keys ret|Sharing stays deliberate
keys ret|Your first five minutes
keys ret|Strip 1
TOUR
  done
  check_browser http://fixture.invalid/ <<'BROWSER'
keys meta_l-spc|Opening picker
type browser|Books\nOffice\nBookmarks\nBrowser
keys ret|Enter a web address or search above.
keys ctrl-l|Enter a web address or search above.
type http://fixture.invalid/|
keys ret|Tilo browser offline ready
BROWSER
  grep -q 'All apps' "$out/16-app-picker.txt"
  grep -q Network "$out/16-browser-picker.txt"
  grep -q 'Tilo browser offline ready' "$out/18-browser-offline.txt"

  # Navigation can succeed while a late address-bar event fails in the title bar.
  printf '%s\n' 'not found: the action of event “tick”' 'Tilo browser offline ready' > "$run/display"
  if wait_app_screen browser-error 'Tilo browser offline ready' 1 0; then
    die 'accepted a rendered page with an action failure'
  fi
  cmp "$run/display" "$out/browser-error-view-error.png"

  # After reboot a restored Terminal can still show the previous hostname.
  printf '%s\n' 'Terminal' 'cycle-tilo' 'Linux guest could not be started: payload: usr/share/locale' > "$run/display"
  if wait_app_screen guest-error 'cycle.?tilo' 1 0; then
    die 'accepted a stale hostname after guest image verification failed'
  fi
  cmp "$run/display" "$out/guest-error-view-error.png"
)
ok 'first login and the tour lead to the Browser app and its rendered page'

cat > "$tmp/bin/skopeo" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$*" > "$TILO_TEST_ARGS"
printf '%s\n' "$REGISTRY_AUTH_FILE" > "$TILO_TEST_AUTH_PATH"
cp "$REGISTRY_AUTH_FILE" "$TILO_TEST_AUTH_COPY"
[ "${TILO_TEST_NAME_UNKNOWN:-0}" != 1 ] || {
  echo 'Error listing repository tags: fetching tags list: name unknown' >&2
  exit 1
}
[ "${TILO_TEST_FAIL:-0}" != 1 ] || exit 19
printf '{"Tags":[]}\n'
EOF
chmod 0755 "$tmp/bin/skopeo"
if result="$(
  PATH="$tmp/bin:$PATH" \
  TILO_DISTROBOX='' \
  TILO_GENERATION_VERIFY_KEY="$tmp/unused.pub" \
  TILO_PUBLISH_REPO='registry.invalid/tilo/tilo' \
  TILO_REGISTRY_CREDS='ci-user:do-not-leak-token' \
  TILO_TEST_ARGS="$tmp/args" \
  TILO_TEST_AUTH_PATH="$tmp/auth-path" \
  TILO_TEST_AUTH_COPY="$tmp/auth-copy" \
    "$generation"
)" \
  && [ "$result" = 1 ] \
  && ! grep -Fq 'do-not-leak-token' "$tmp/args" \
  && grep -Fq 'registry.invalid/tilo/tilo' "$tmp/args" \
  && grep -Fq 'Y2ktdXNlcjpkby1ub3QtbGVhay10b2tlbg==' "$tmp/auth-copy" \
  && [ ! -e "$(cat "$tmp/auth-path")" ]; then
  ok 'generation lookup securely materializes and removes explicit credentials'
else
  bad 'generation lookup did not protect or clean its temporary registry auth'
fi

if ! PATH="$tmp/bin:$PATH" \
    TILO_DISTROBOX='' \
    TILO_PUBLISH_REPO='registry.invalid/tilo/tilo' \
    TILO_REGISTRY_CREDS='ci-user:do-not-leak-token' \
    TILO_TEST_ARGS="$tmp/fail-args" \
    TILO_TEST_AUTH_PATH="$tmp/fail-auth-path" \
    TILO_TEST_AUTH_COPY="$tmp/fail-auth-copy" \
    TILO_TEST_FAIL=1 \
    "$generation" >/dev/null 2>&1 \
  && [ -s "$tmp/fail-auth-path" ] \
  && [ ! -e "$(cat "$tmp/fail-auth-path")" ]; then
  ok 'registry auth cleanup also runs when the lookup command fails'
else
  bad 'failed generation lookup retained its temporary registry auth'
fi

if result="$(
  PATH="$tmp/bin:$PATH" \
  TILO_DISTROBOX='' \
  TILO_GENERATION_VERIFY_KEY="$tmp/unused.pub" \
  TILO_PUBLISH_REPO='registry.invalid/tilo/tilo' \
  TILO_REGISTRY_CREDS='ci-user:do-not-leak-token' \
  TILO_ALLOW_EMPTY_SERIES=1 \
  TILO_TEST_ARGS="$tmp/bootstrap-args" \
  TILO_TEST_AUTH_PATH="$tmp/bootstrap-auth-path" \
  TILO_TEST_AUTH_COPY="$tmp/bootstrap-auth-copy" \
  TILO_TEST_NAME_UNKNOWN=1 \
    "$generation"
)" && [ "$result" = 1 ]; then
  ok 'validation can bootstrap an authenticated repository with no published series'
else
  bad 'validation could not bootstrap a genuinely absent published series'
fi

cycle_output="$tmp/cycle-output"
cycle_runtime="$tmp/runtime"
mkdir -p "$cycle_runtime"
if TILO_DISTROBOX='' TILO_INSTALLER_OUTPUT="$cycle_output" \
    XDG_RUNTIME_DIR="$cycle_runtime" TILO_VM_CYCLE='release-42-x86_64' \
    "$vm" init-cycle >/dev/null \
  && [ -d "$cycle_output/vm-cycles/release-42-x86_64" ] \
  && [ -d "$cycle_runtime/tilo-vm-release-42-x86_64" ]; then
  touch "$cycle_output/vm-cycles/release-42-x86_64/stale-target"
  touch "$cycle_runtime/tilo-vm-release-42-x86_64/stale-tpm"
  if TILO_DISTROBOX='' TILO_INSTALLER_OUTPUT="$cycle_output" \
      XDG_RUNTIME_DIR="$cycle_runtime" TILO_VM_CYCLE='release-42-x86_64' \
      "$vm" init-cycle >/dev/null \
    && [ ! -e "$cycle_output/vm-cycles/release-42-x86_64/stale-target" ] \
    && [ ! -e "$cycle_runtime/tilo-vm-release-42-x86_64/stale-tpm" ]; then
    ok 'cycle initialization removes stale disk, TPM and firmware state'
  else
    bad 'cycle initialization retained stale mutable state'
  fi
else
  bad 'cycle initialization did not create isolated storage and runtime roots'
fi
if ! TILO_DISTROBOX='' TILO_INSTALLER_OUTPUT="$cycle_output" \
    TILO_RUN='/' XDG_RUNTIME_DIR="$cycle_runtime" \
    TILO_VM_CYCLE='release-unsafe-runtime' \
    "$vm" init-cycle >/dev/null 2>&1; then
  ok 'cycle initialization refuses a non-cycle runtime path'
else
  bad 'cycle initialization accepted a broad runtime deletion target'
fi

case "$(uname -m)" in
  x86_64|amd64) wrong_arch=aarch64 ;;
  *) wrong_arch=x86_64 ;;
esac
if "$repo/os/dev/assert-native-arch.sh" "$(uname -m)" >/dev/null \
  && ! "$repo/os/dev/assert-native-arch.sh" "$wrong_arch" >/dev/null 2>&1; then
  ok 'native architecture assertion accepts the host and rejects a mismatched job'
else
  bad 'native architecture assertion does not fail closed'
fi

# A freshly written disk is flushed before a VM boots it, or the guest's first
# flush waits on the host's writeback of the whole image and the boot budget
# measures the host's disk.
if grep -Fq "inenv \"sync -- '\$QCOW'\"" "$repo/os/dev/disk-image.sh" \
   && grep -Fq "inenv \"sync -- '\$RAW'\"" "$repo/os/dev/disk-image.sh"; then
  ok 'disk-image.sh writes its image out before anything boots it'
else
  bad 'a booted disk can still be dirty in the host page cache'
fi

exit "$fail"
