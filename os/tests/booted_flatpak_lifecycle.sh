#!/usr/bin/env bash
# Search opens a Store review. Install and launch a real app, then uninstall
# it without losing its data. Use a disposable device and workspace only.
#
#   VM_KEYS=os/dev/vm.sh RUNNER='os/dev/vm.sh ssh' os/tests/booted_flatpak_lifecycle.sh
# RUNNER executes a shell command as the signed-in person. VM_KEYS supplies
# real keyboard presses for changes that require the person's gesture.
set -uo pipefail

RUNNER="${RUNNER:-}"
CONTROL="${CONTROL:-}"
: "${VM_KEYS:?set VM_KEYS to the dev VM controller for this guest}"
APP="${APP:-io.github.mike632t.x11-calc}"
APP_NAME="${APP_NAME:-}"
RUNTIME="${RUNTIME:-org.freedesktop.Platform}"
X86_ONLY="${X86_ONLY:-com.valvesoftware.Steam}"
X86_ONLY_NAME="${X86_ONLY_NAME:-Steam}"
STORE_NAME="App Store"
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

on() {
  if [ -n "$RUNNER" ]; then $RUNNER "$*"; else bash -c "$*"; fi
}
control() {
  if [ -n "$CONTROL" ]; then $CONTROL "$@"; else on "tilo-control $*"; fi
}
ok()  { printf 'ok    %s\n' "$*"; }
die() {
  printf 'FAIL  %s\n' "$*" >&2
  # Search can fail before the Store has a window to inspect.
  "$VM_KEYS" shot store-failure >/dev/null || true
  exit 1
}

press() {
  if ! on "$ATSPI click '$store_bus' '$1' --focus-only --timeout 60"; then
    die "Cannot focus $1 on the Store page: $(on "timeout 15 $ATSPI names '$store_bus'" | tail -30)"
  fi
  "$VM_KEYS" keys ret || die "Could not press $1"
}

device_apps() { on "flatpak list --system --app --columns=application" | tr -d '\r'; }
has_app() {
  local apps
  apps=$(device_apps) || die "cannot read the system Flatpak list"
  grep -Fx "$1" <<<"$apps" >/dev/null
}
device_runtimes() { on "flatpak list --system --runtime --columns=application" | tr -d '\r'; }

# The Store job ends at workspace admission. The device daemon deploys
# or removes the app separately. Report only this app's failure.
check_deployment() {
  local failure
  failure=$(on "journalctl -b -u tilo-runtime.service --no-pager -o cat -g '$1'" |
    tr -d '\r' | grep -F "app/$APP/" | sed -E 's/\x1b\[[0-9;]*m//g' | tail -1)
  [ -z "$failure" ] || die "$failure"
}

on 'echo reachable' | grep -q reachable || die "cannot run commands on the subject (RUNNER='$RUNNER')"
on 'command -v flatpak' >/dev/null || die "the subject has no flatpak"
on "flatpak remotes --system --columns=name,options" | grep -q '^flathub' \
  || die "the subject has no Flathub remote"
has_app "$APP" && die "$APP is already installed"
on "test ! -e \$HOME/.var/app/$APP" || die "This account already has data for $APP"
SCRATCH=$(on "mktemp -d /tmp/tilo-flatpak.XXXXXXXX" | tr -d '\r') || die "cannot create scratch directory"
[[ $SCRATCH =~ ^/tmp/tilo-flatpak\.[[:alnum:]]+$ ]] || die "invalid scratch directory"
trap 'on "rm -rf -- $SCRATCH"' EXIT
ATSPI_DIR="$SCRATCH/atspi"
ATSPI="env TILO_ATSPI_CLIENT=$ATSPI_DIR/atspi_external_client.py $ATSPI_DIR/installed-atspi-apps.sh"
on "mkdir -m 0700 $ATSPI_DIR && cat > $ATSPI_DIR/atspi_external_client.py" \
  < "$REPO/tools/atspi_external_client.py" || die "cannot copy the AT-SPI client into the subject"
on "cat > $ATSPI_DIR/installed-atspi-apps.sh && chmod 0700 $ATSPI_DIR/*" \
  < "$REPO/os/tests/installed_atspi_apps.sh" || die "cannot copy the AT-SPI wrapper into the subject"

# Refresh the same public metadata as the scheduled job without upgrading
# unrelated apps. The running search worker must pick up the new catalogue.
on /usr/libexec/tilo-flathub-catalogue || die "could not refresh Flathub"
if [[ $(on 'uname -m' | tr -d '\r') != x86_64 ]]; then
  on "$ATSPI action '$X86_ONLY_NAME' '$STORE_NAME' --expect 'Only built for x86_64' --close-package so.tilo.store" \
    || die "Could not review and close the Store page for $X86_ONLY"
  has_app "$X86_ONLY" && die "$X86_ONLY was installed"
  ok "$X86_ONLY_NAME is discoverable and explains its processor requirement"
fi

# Flatpak's summary uses the application id's short name until AppStream
# supplies the display name. Resolve the name by id before opening the page.
if [[ -z $APP_NAME ]]; then
  APP_NAME=$(on 'cat "${XDG_CACHE_HOME:-$HOME/.cache}/tilo/flathub/$(uname -m).tsv"' \
    | tr -d '\r' | awk -F '\t' -v id="$APP" '$1 == id && !found {print $2; found=1}') \
    || die "Could not read the refreshed Flathub listing"
fi
[[ -n $APP_NAME ]] || die "Flathub does not list $APP for this device"
printf -v result '%q' "$APP_NAME"
opened=$(on "$ATSPI open '$STORE_NAME' --result $result" | tr -d '\r' | tail -1) \
  || die "Cannot open the Store page for $APP_NAME"
store_bus="${opened% *}"
[[ ${opened##* } =~ ^[0-9]+$ ]] || die "The Store did not open: $opened"
has_app "$APP" && die "Search installed $APP without review"
press Install
started=$SECONDS
deadline=$((SECONDS + 900))
next_report=$((started + 30))
until has_app "$APP"; do
  names=$(on "$ATSPI names '$store_bus'" | tr -d '\r') || die "Lost the Store during installation"
  if failure=$(grep -Ex 'Could not finish|Save failed(: .*)?' <<<"$names"); then
    # The banner title alone doesn't say why the job failed. Read only
    # this app's error, without dumping the workspace catalogue.
    reason=$(on "timeout 10 tilo --json do store#read" |
      jq -r --arg id "$APP" '.result.fields.apps.items[].fields | select(.identity == $id) | .failed // empty')
    die "The Store could not install $APP: $failure${reason:+ — $reason}"
  fi
  check_deployment 'the Flatpak a workspace runs did not install'
  if (( SECONDS >= next_report )); then
    runtimes=$(device_runtimes) || die "cannot read the device's runtimes"
    phase="waiting for $RUNTIME"
    if grep -Fx "$RUNTIME" <<<"$runtimes" >/dev/null; then phase="$RUNTIME installed"; fi
    printf 'Waiting for %s (%s s, %s)\n' "$APP" "$((SECONDS - started))" "$phase"
    next_report=$((SECONDS + 60))
  fi
  [ "$SECONDS" -lt "$deadline" ] || die "$APP was not installed within 900 s"
  sleep 5
done
ok "$APP installed from search on this device in $((SECONDS - started)) s"
device_runtimes | grep -Fx "$RUNTIME" >/dev/null || die "$APP was installed without its runtime $RUNTIME on this device"
press Open
deadline=$((SECONDS + 120))
# The shell holds a place for the app before it starts. Its first-run
# dialog can belong to Zenity and name the app only in the title.
until resource=$(control windows --json | jq -er --arg app "$APP" '
  first(.[] | select(.window != null and .frames > 0 and
    (.app_id == $app or .app_id == ($app + ".desktop") or
     ((.title // "") | ascii_downcase | contains($app | split(".") | last | ascii_downcase))))
    | .resource // "desktop:tab:\(.tab)")
'); do
  [ "$SECONDS" -lt "$deadline" ] || die "$APP did not open a window after installing: $(control windows --json)"
  sleep 3
done
ok "$APP opened a window once installed"
# Killing the process leaves the shell showing a crash alongside the Store.
# Close the tab that painted the window, even if its title has since changed.
[[ $resource =~ ^desktop:tab:[0-9]+$ ]] || die "invalid tab for $APP"
on "tilo do $resource#close-tab" >/dev/null || die "could not close $APP"
deadline=$((SECONDS + 30))
until control windows --json | jq -e --arg resource "$resource" '
  all(.[]; (.resource // "desktop:tab:\(.tab)") != $resource)
' >/dev/null; do
  [ "$SECONDS" -lt "$deadline" ] || die "$APP stayed open after closing its tab"
  sleep 1
done
on "mkdir -p \$HOME/.var/app/$APP/data && echo kept > \$HOME/.var/app/$APP/data/tilo-check" \
  || die "could not write the data to keep"
press Uninstall
deadline=$((SECONDS + 300))
while has_app "$APP"; do
  check_deployment 'the Flatpak no workspace names did not remove'
  [ "$SECONDS" -lt "$deadline" ] || die "Uninstall did not remove $APP"
  sleep 3
done
ok "the App Store removed $APP"
[ "$(on "cat \$HOME/.var/app/$APP/data/tilo-check" | tr -d '\r')" = kept ] \
  || die "removing $APP deleted its data"
ok "$APP's data stayed"
remaining=$(device_apps) || die "cannot read the remaining apps"
if [ -z "$remaining" ]; then
  # Flatpak removes unused runtimes in a second transaction.
  while true; do
    runtimes=$(device_runtimes) || die "cannot read the remaining runtimes"
    grep -Fx "$RUNTIME" <<<"$runtimes" >/dev/null || break
    [ "$SECONDS" -lt "$deadline" ] || die "the runtime $RUNTIME stayed although no installed app uses it"
    sleep 3
  done
  ok "the runtime no app uses any more was removed"
else
  ok "other apps on this device remain, so their runtimes stay"
fi
on "rm -f \$HOME/.var/app/$APP/data/tilo-check"
on "$ATSPI close-window '$store_bus' so.tilo.store" || die "could not close the App Store"
ok "a Flathub app was found, installed, opened and removed through Tilo's own paths"
