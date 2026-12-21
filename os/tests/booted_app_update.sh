#!/usr/bin/env bash
# The system image's apps update, launch and roll back through the app
# registry, like any other app, on a booted and logged-in Tilo: from `app`,
# from `tilo app update`, and from the App Store.
#
#   VM_KEYS=./os/dev/vm.sh RUNNER='./os/dev/vm.sh ssh' ./os/tests/booted_app_update.sh   # a booted dev VM
#
# The session must be unlocked and accessibility on
# (org.a11y.Status IsEnabled), as on a signed-in seat.
#
# A dev image is the production image plus dev tooling; this needs one piece
# of that tooling, tilo-test-registry, which serves newer versions of the
# installed Notes repacked from its own payload, signed by keys made for
# the run. Everything the check drives is the production path: `app repo
# add` pins the registry's owner key, `app update` / `app rollback` resolve
# offers and hand the signed packages to app, the App Store updates
# through the app host, and the desktop's palette launches what the store
# now says runs.
#
#   0. Terminal and Files are tapps: the palette opens each from its
#      package's payload.
#   1. `app list --installed` shows Notes as installed, from the image.
#   2. `app update so.tilo.notes` installs the registry's newest version
#      this OS can run: the registry also offers a newer build that requires
#      a system interface version the image does not serve, and it is passed
#      over. The palette opens the update: the launched app's payload is the
#      updated package, not the image's.
#   3. `app rollback` restores a version the workspace used before.
#      Removing the workspace update exposes the image's version again.
#   3b. Installing an incompatible file is refused and the image copy still launches.
#   4. `tilo app update` updates every app with an update, saying what it
#      does as it goes, within a bound.
#   5. The App Store reads the repositories `app repo` edits (the test
#      registry added there), keeps no list of its own, its Update all apps
#      updates Notes, and Notes' details show the catalogue's
#      description and version.
#
# The registry runs on loopback in a throwaway VM. The CLI and App Store
# share its workspace's repositories. Exit codes: 0 every step held; 1 one failed.
set -uo pipefail

RUNNER="${RUNNER:-}"
: "${VM_KEYS:?set VM_KEYS to the dev VM controller for this guest}"
APP="${APP:-so.tilo.notes}"
APP_NAME="${APP_NAME:-Notes}"
STORE_NAME="App Store"
NEWER="9999.0.0"
PREVIOUS="9998.0.0"
UNSERVED="10000.0.0"
INTERFACES="/usr/share/tilo/system-interfaces.toml"
SCRATCH="/tmp/tilo-app-update-check"
# The external AT-SPI client and its session wrapper are test tooling the
# image does not ship: they are copied from this checkout into the scratch
# directory (over RUNNER's stdin) before the first use.
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
ATSPI_DIR="$SCRATCH/atspi"
ATSPI="env TILO_ATSPI_CLIENT=$ATSPI_DIR/atspi_external_client.py $ATSPI_DIR/installed-atspi-apps.sh"

on() {
  if [ -n "$RUNNER" ]; then $RUNNER "$@"; else bash -c "$*"; fi
}
ok()  { printf 'ok    %s\n' "$*"; }
die() {
  printf 'FAIL  %s\n' "$*" >&2
  if [ -n "${store_bus:-}" ]; then
    "$VM_KEYS" shot store-failure >/dev/null || true
    on "timeout 15 $ATSPI names '$store_bus'" 2>&1 | tail -80 >&2 || true
  fi
  on "tail -20 $SCRATCH/registry.log 2>/dev/null" >&2 || true
  exit 1
}
added_test=false
disabled_main=false
cleanup() {
  local status=$?
  # The following store checks use this same workspace. Remove the
  # loopback source before stopping it, including on an interrupted update.
  if $disabled_main; then
    app repo enable "'Tilo main'" >/dev/null || status=1
  fi
  if $added_test; then
    app repo remove test >/dev/null || status=1
  fi
  on "kill \$(cat $SCRATCH/registry.pid) 2>/dev/null; rm -f $SCRATCH/registry.pid" >/dev/null 2>&1 || true
  exit "$status"
}

app() { on "TILO_STORE_CACHE_DIR=$SCRATCH/cache app $*"; }

# "<version> <from>" of the installed app.
installed() {
  app list --installed | tr -d '\r' | awk -v id="$APP" '$1 == id { gsub(/[()]/, "", $3); print $2, $3 }'
}

expect_installed() {
  # Workspace actions record the release. The device fetches and verifies
  # it separately. Only wait for changes the caller requested.
  local want="$1" got deadline=$((SECONDS + ${2:-0}))
  while :; do
    got="$(installed)" || die "cannot list installed apps"
    [ "$got" = "$want" ] && break
    if [ "$SECONDS" -ge "$deadline" ]; then
      on "timeout 10 tilo --json do workspace/apps#installed" |
        jq -c --arg app "$APP" '[.result.apps[] | select(.app == $app) | {app, version, pinned, key, verified}]' >&2
      on "timeout 10 tilo --json do workspace/apps#earlier app=$APP" |
        jq -c '[.result.releases[] | {version, package, surface}]' >&2
      die "expected $APP to be installed as '$want', app list --installed says '$got'"
    fi
    sleep 1
  done
  ok "$APP is installed as $want"
}

# The package id of the copy that runs, from the store.
running_package() {
  on "app inspect $APP" | tr -d '\r' | sed -n 's/^package-id *: tapp://p'
}

rollback_update() {
  local out
  out="$(app rollback "$APP" --to "$PREVIOUS" 2>&1)" || die "app rollback $APP failed: $out"
  printf '%s\n' "$out"
  expect_installed "$PREVIOUS user" 60
}

rollback_to_image() {
  local out
  rollback_update
  out="$(app remove "$APP" 2>&1)" || die "app remove $APP failed: $out"
  expect_installed "$image_version image" 60
  [ "$(running_package)" = "$image_package" ] || die "rolling back did not return to the image's package"
}

# Open an app by name through the palette or directly by package id. Prints "<bus> <pid>".
# A launch of a copy the store no longer holds never presents a window, and
# the client would wait for one indefinitely: bound each try, so the caller
# retries once the desktop has reread the store.
open_app() {
  local opened
  opened="$(on "timeout 60 $ATSPI open '$1' ${2:+--package $2}" | tr -d '\r' | tail -1)" || return "$?"
  # Only a hosted window can be closed through the shell. A spare process
  # may have no identifiable PID, but its window still needs closing.
  [[ $opened =~ ^:[0-9]+[.][0-9]+@/[a-zA-Z0-9_/]+[[:space:]][0-9]+$ ]] || return 1
  printf '%s\n' "$opened"
}

# Open Notes through the palette and require that the launched process
# runs `package`'s payload. The desktop rereads the store on change (and at
# most 30 s later), so a launch of the previous copy is retried.
expect_launch() {
  expect_launch_of "$APP_NAME" "$APP" "$1"
}

# A hosted window receives the signed module as a sealed descriptor. Its
# process may predate the update. Read only bindings made during this open,
# so an earlier launch of the same package cannot satisfy a rollback check.
expect_launch_of() {
  local name="$1" app_id="$2" package="$3" deadline=$((SECONDS + 90))
  local log='$HOME/.local/state/tilo/session-logs/latest.log' offset opened open_status bound
  while :; do
    offset="$(on "wc -c < \"$log\"" | tr -d '[:space:]')" || offset=""
    [[ $offset =~ ^[0-9]+$ ]] || die "cannot read the session log before opening $name"
    open_status=0
    opened="$(open_app "$name")" || open_status=$?
    # A binding can precede a timed-out window lookup. Report this attempt's
    # binding even then, and discard partial output from a failed log read.
    bound="$(on "tail -c +$((offset + 1)) \"$log\"" | tr -d '\r' |
      awk -v app="$app_id" '
        /^[^ ]+ +INFO tilo::launch_latency: a window was bound to the app / &&
          index($0, " app=" app " ") { last = $0 }
        END { print last }
      ' | sed -nE 's/.* package_hash=([0-9a-f]{64})([[:space:]].*)?$/\1/p')" || bound=unreadable
    if [[ $open_status == 0 && -n $opened ]]; then
      on "$ATSPI close-window '${opened% *}' '$app_id'" || die "could not close $name"
      if [[ $bound =~ ^[0-9a-f]{64}$ && $bound == "$package" ]]; then
        ok "$name launched from package $package"
        return
      fi
    fi
    [ "$SECONDS" -lt "$deadline" ] || die "$name expected package $package, last binding: ${bound:-none}, open status: $open_status, last open: '$opened'"
    sleep 5
  done
}

on 'echo reachable' | grep -q reachable || { echo "FAIL  cannot run commands on the subject (RUNNER='$RUNNER')" >&2; exit 1; }
on "command -v tilo-test-registry" >/dev/null || die "tilo-test-registry is not installed (a dev image ships it)"

on "rm -rf $SCRATCH && mkdir -p $SCRATCH/cache" || die "cannot create $SCRATCH"
on "mkdir -m 0700 $ATSPI_DIR && cat > $ATSPI_DIR/atspi_external_client.py" \
  < "$REPO/tools/atspi_external_client.py" || die "cannot copy the AT-SPI client into the guest"
on "cat > $ATSPI_DIR/installed-atspi-apps.sh && chmod 0700 $ATSPI_DIR/*" \
  < "$REPO/os/tests/installed_atspi_apps.sh" || die "cannot copy the AT-SPI wrapper into the guest"

# --- 0. Terminal and Files are tapps ------------------------------------------
for app in "Terminal so.tilo.terminal" "Files so.tilo.file-explorer"; do
  set -- $app
  package="$(on "app inspect $2" | tr -d '\r' | sed -n 's/^package-id *: tapp://p')"
  [ -n "$package" ] || die "app inspect $2 names no package id"
  expect_launch_of "$1" "$2" "$package"
done

# --- 1. installed from the image ---------------------------------------------
image="$(installed)"
case "$image" in
  *" image") ok "$APP is installed from the system image: $image" ;;
  *) die "app list --installed does not show $APP as an image app: '$image'" ;;
esac
image_version="${image% image}"
image_package="$(running_package)"
[ -n "$image_package" ] || die "app inspect $APP names no package id"

# --- a test registry offering two newer versions -------------------------------
on "nohup tilo-test-registry --app $APP --version $NEWER --version $PREVIOUS --incompatible $UNSERVED \
      > $SCRATCH/registry.json 2> $SCRATCH/registry.log < /dev/null & echo \$! > $SCRATCH/registry.pid" \
  || die "cannot start tilo-test-registry"
trap cleanup EXIT
for _ in $(seq 1 120); do
  on "test -s $SCRATCH/registry.json" && break
  sleep 1
done
announce="$(on "cat $SCRATCH/registry.json" | tr -d '\r')"
url="$(jq -r .url <<<"$announce")"
owner="$(jq -r .owner_key <<<"$announce")"
[[ $url == http://127.0.0.1:* && $owner =~ ^[0-9a-f]{64}$ ]] || die "tilo-test-registry did not come up: '$announce'"
unserved_needs="$(jq -r --arg v "$UNSERVED" '.interfaces[$v] | join(",")' <<<"$announce")"
[[ $unserved_needs == *system@* ]] || die "the test registry's $UNSERVED requires no system interface: '$unserved_needs'"
ok "test registry at $url offers $NEWER, $PREVIOUS and $UNSERVED (needs $unserved_needs)"
on "grep -q '^system *= *[0-9]' $INTERFACES" || die "the image does not declare the system interface in $INTERFACES"
ok "the image serves $(on "grep '^system' $INTERFACES" | tr -d '\r')"
repos=$(app repo list --json) || die "cannot read the workspace repositories"
jq -e 'all(.registry[]; .name != "test")' <<<"$repos" >/dev/null || die "a test repository already exists"
app repo add test "$url" --owner-key "$owner" >/dev/null || die "app repo add test failed"
added_test=true
if jq -e 'any(.registry[]; .name == "Tilo main" and .enabled)' <<<"$repos" >/dev/null; then
  app repo disable "'Tilo main'" >/dev/null || die "could not disable the main repository for this check"
  disabled_main=true
fi

# --- 2. update and launch -------------------------------------------------------
# Rollback follows workspace history. A registry listing alone makes no history.
out="$(app install "$APP" --version "$PREVIOUS" 2>&1)" || die "installing $PREVIOUS failed: $out"
expect_installed "$PREVIOUS user" 60
out="$(app update "$APP" 2>&1)" || die "app update $APP failed: $out"
printf '%s\n' "$out"
expect_installed "$NEWER user" 60
updated_package="$(running_package)"
[ -n "$updated_package" ] && [ "$updated_package" != "$image_package" ] \
  || die "the update did not change the package that runs ($updated_package)"
expect_launch "$updated_package"

# --- 3. roll back: the registry's previous version, then the image's ------------
rollback_to_image
expect_launch "$image_package"

# --- 3b. a build for an interface the OS does not serve --------------------------
on "curl -fsS -o $SCRATCH/unserved.tapp $url/$APP-$UNSERVED.tapp" || die "cannot fetch $UNSERVED from the test registry"
publisher="$(jq -r .publisher_key <<<"$announce")"
out="$(on "app update $APP --from $SCRATCH/unserved.tapp --require-publisher $publisher --allow-self-signed" 2>&1)" \
  && die "app installed $UNSERVED, which needs $unserved_needs: $out"
grep -q "needs system interfaces this Tilo does not provide" <<<"$out" \
  || die "app refused $UNSERVED without naming the interface: $out"
ok "app refuses $UNSERVED: $(grep -o 'system@[0-9]* ([^)]*)' <<<"$out" | head -1)"
expect_installed "$image_version image"

# This OS serves the interface declaration compiled into its binaries.
# The image_apps installer scenario exercises changing OS versions and
# falling back after rollback with two different declarations.
expect_launch "$image_package"

# --- 4. tilo app update ----------------------------------------------------------
out="$(on "TILO_STORE_CACHE_DIR=$SCRATCH/cache timeout 300 tilo app update" 2>&1)" \
  || die "tilo app update failed or exceeded 300 s: $out"
for line in "Checking " "update available" "Updating $APP_NAME $image_version -> $NEWER" "updated 1"; do
  grep -qF "$line" <<<"$out" || die "tilo app update did not report '$line':
$out"
done
expect_installed "$NEWER user" 60
ok "tilo app update updated $APP and said so as it went"
# Leave the workspace on its previous version. Removing the workspace
# record makes the built-in copy available only on the device.
rollback_update

# --- 5. the App Store ------------------------------------------------------------
# The Store must see the repository added once through the CLI above.
opened="$(open_app "$STORE_NAME" so.tilo.store)" || die "the App Store did not open"
store_bus="${opened% *}"
# A new Store window has no authority to read a member's app list on
# its own. Wait for the initial read to settle before pressing Refresh.
deadline=$((SECONDS + 60))
while :; do
  state="$(on "timeout 10 tilo --json do store#read" | jq -r '
    .result.fields | if .reading != "" then "reading"
    elif .trouble == "" then "ready" else "refresh" end')" || die "cannot read Store state"
  case "$state" in
    ready) break ;;
    refresh) "$VM_KEYS" keys ctrl-r || die "could not refresh apps"; break ;;
  esac
  [ "$SECONDS" -lt "$deadline" ] || die "the Store did not finish reading"
  sleep 1
done
# The catalogue can expose its filters only after the first successful read.
on "$ATSPI click '$store_bus' 'Updates' --timeout 30" || die "could not browse updates"
# A package can already be installed while the Store is still replacing
# the Updates rows. Follow the same row in the rendered list on both sides
# of the update. A failed snapshot or a missing sidebar proves neither.
wait_for_update_row() {
  local want=$1 names deadline=$((SECONDS + 60))
  while ((SECONDS < deadline)); do
    if names=$(on "$ATSPI names '$store_bus'" | tr -d '\r') &&
       grep -Fxq 'On this device' <<<"$names"; then
      if grep -Fxq 'Save failed' <<<"$names"; then
        die "the Store could not save its changes while checking Updates"
      fi
      # Updates is always in the sidebar. Wait for the matching page
      # heading before treating a featured app as an update.
      if [[ $(grep -Fxc Updates <<<"$names") -lt 2 ]]; then
        sleep 1
        continue
      fi
      if grep -Fxq "$APP_NAME" <<<"$names"; then
        [[ $want == present ]] && return 0
      else
        [[ $want == absent ]] && return 0
      fi
    fi
    sleep 1
  done
  die "expected $APP_NAME to be $want under Updates"
}
wait_for_update_row present
ok "$APP_NAME appears under Updates"
# Use the keyboard on the actual button. Invoking an application command
# over AT-SPI alone does not carry a press from the logged-in person.
press_store_control() {
  on "$ATSPI click '$store_bus' '$1' --focus-only --timeout 30" || die "could not focus $1"
  "$VM_KEYS" keys ret || die "could not press $1"
}
press_store_control 'Update all apps'
expect_installed "$NEWER user" 180
wait_for_update_row absent
ok "the App Store updated $APP to $NEWER"

on "$ATSPI click '$store_bus' 'On this device' --timeout 60" || die "could not browse installed apps"
# The Updates list also had a Notes row. Wait until the installed list
# has painted its own summary before focusing a row with the same name.
deadline=$((SECONDS + 60))
until on "$ATSPI names '$store_bus'" | tr -d '\r' | grep -E '^[0-9]+ installed(,|$)' >/dev/null; do
  [ "$SECONDS" -lt "$deadline" ] || die "the installed list never appeared"
  sleep 1
done
press_store_control "$APP_NAME"
details=""
deadline=$((SECONDS + 60))
until grep -q "offered by a test registry" <<<"$details" && grep -q "$NEWER" <<<"$details"; do
  [ "$SECONDS" -lt "$deadline" ] || die "the details of $APP_NAME do not show the catalogue's description and version:
$details"
  sleep 2
  details="$(on "$ATSPI names '$store_bus'" 2>&1)"
done
grep -q "Catalogue details are unavailable" <<<"$details" \
  && die "the App Store still says its catalogue details are unavailable"
ok "the App Store shows the description and version $NEWER for $APP_NAME"
on "ls \$HOME/.local/share/tilo-workspaces/*/so.tilo.store/.config/tilo-store/registries.toml" >/dev/null 2>&1 \
  && die "the App Store keeps a repository list of its own in its sandbox"
ok "the App Store used the repositories app repo edits, and kept no copy"
on "$ATSPI close-window '$store_bus' so.tilo.store" || die "could not close the App Store"
expect_launch "$(running_package)"

ok "$APP updated, launched and rolled back through the registry, the CLI and the App Store"

# The installed store reads this workspace's repositories. Exercise it
# before the EXIT trap removes the test source and stops its server.
opened="$(open_app Terminal so.tilo.terminal)" || die "could not open Terminal for the store check"
store_status=0
RUNNER="$RUNNER" "$REPO/os/tests/booted_app_store.sh" || store_status=$?
on "$ATSPI close-window '${opened% *}' so.tilo.terminal" || die "could not close Terminal"
((store_status == 0)) || die "the installed app store check failed"
