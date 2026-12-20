#!/usr/bin/env bash
# What a booted Tilo image has to be able to do with its preinstalled apps.
#
#   ./os/tests/booted_app_store.sh            # over SSH into a running vm.sh guest
#   OS_ROOT=/ ./os/tests/booted_app_store.sh  # on the machine itself
#
# Everything the image build asserts is about files it just wrote. None of it
# survives the question "does this work once it has booted", which is the claim
# that keeps being made without evidence: an image that ships 46 packages, a
# registry listing them, a runtime bundle and a package manager, and no proof
# that any of them resolve on a running system.
#
# Run it against a guest by exporting a RUNNER that executes a command there:
#
#   RUNNER='sshpass -p pw ssh -p 2222 user@127.0.0.1' ./os/tests/booted_app_store.sh
#
# A check that cannot observe its subject FAILS. There is no skip path: if the
# registry cannot be read, that is a failure, not an absence of information.
#
# Exit codes: 0 all assertions hold; 1 at least one failed.
set -uo pipefail

RUNNER="${RUNNER:-}"
STORE="${STORE:-/usr/share/tilo-apps}"
RUNTIME_RELEASE="${RUNTIME_RELEASE:-2026.07}"
# How many packages the store must list. The image build fails unless every app
# with a built binary installs, so this is a floor, not a guess — set it to what
# the build reported and a silently-shrinking store is caught.
MIN_PACKAGES="${MIN_PACKAGES:-40}"

fail=0
ok()  { printf 'ok    %s\n' "$*"; }
bad() { printf 'FAIL  %s\n' "$*" >&2; fail=1; }

# Run a command on the subject (guest or local). Never swallows failure: the
# caller decides, and the output is returned either way.
on() {
  if [ -n "$RUNNER" ]; then $RUNNER "$@"; else bash -c "$*"; fi
}

# --- 0. we can reach the subject at all --------------------------------------
if ! on 'echo reachable' | grep -q reachable; then
  bad "cannot run commands on the subject (RUNNER='$RUNNER'). Every assertion
      below would report nothing rather than something, so stop here."
  exit 1
fi
ok "the subject is reachable"

# --- 1. the system app store is populated ------------------------------------
rows="$(on "grep -c '^\[\[entry\]\]' $STORE/registry.toml 2>/dev/null" | tr -d '\r')"
case "$rows" in
  ''|*[!0-9]*) bad "$STORE/registry.toml is unreadable or has no [[entry]] rows.
      The launcher reads this file; an empty one is an empty command palette." ;;
  *) if [ "$rows" -ge "$MIN_PACKAGES" ]; then
       ok "$STORE/registry.toml lists $rows packages"
     else
       bad "$STORE/registry.toml lists only $rows packages (expected >= $MIN_PACKAGES)"
     fi ;;
esac

# Rows are worthless if the payload they point at is not there. Check every one
# rather than a sample — this is the failure mode of recording absolute paths
# from a build stage.
missing="$(on "awk -F'\"' '/^payload_root/ {print \$2}' $STORE/registry.toml \
                 | while read -r p; do [ -e \"\$p\" ] || echo \"\$p\"; done" | tr -d '\r')"
if [ -z "$missing" ]; then
  ok "every registry row's payload path exists on the booted system"
else
  bad "registry rows point at payloads that are not there:
$(printf '%s\n' "$missing" | sed 's/^/      /')"
fi

# --- 2. the registry is what a reader of the store actually sees -------------
# The file being right and a reader seeing it are different claims: the store is
# merged with a per-user one behind SYSTEM_DATA_DIR, and a wrong constant there
# shows up as an empty palette with a perfectly good registry.toml. `app
# list` goes through that same read path, so it is the cheapest way to exercise
# it without a compositor. The palette itself is proved by screenshot.
listed="$(on 'app list 2>&1' | grep -cE '^[a-z0-9.-]+\.[a-z0-9-]+' | tr -d '\r')"
if [ "${listed:-0}" -ge "$MIN_PACKAGES" ]; then
  ok "app list reports $listed packages from the system store"
else
  bad "app list reported $listed packages (expected >= $MIN_PACKAGES):
$(on 'app list 2>&1' | head -8 | sed 's/^/      /')"
fi
if on 'command -v tilo-launcher' >/dev/null 2>&1; then
  ok "tilo-launcher is on PATH, so the palette has something to exec"
else
  bad "tilo-launcher is not on PATH, so nothing can start a packaged app"
fi

# --- 3. the runtime bundle every app declares actually resolves --------------
# This is what RuntimeBundleMissing is: the manifest names the runtime build
# tilo-runtime/<release>+native.<digest> and the launcher refuses to start the
# app when /usr/lib/tilo-runtime/<that version>/ has no bundle.toml. Every
# preinstalled app names the one build the image bakes. Assert the file, then
# assert the tool agrees it is valid.
RUNTIME_VERSION="$(on "sed -n 's|^runtime *= *\"tilo-runtime/\\($RUNTIME_RELEASE+native\\.[0-9a-f]*\\)\".*|\\1|p' $STORE/pkgs/*.pkg/manifest.toml | sort -u")"
if [ -n "$RUNTIME_VERSION" ] && [ "$(printf '%s\n' "$RUNTIME_VERSION" | grep -c .)" = 1 ]; then
  ok "every preinstalled app names one runtime build: $RUNTIME_VERSION"
else
  bad "preinstalled apps do not all name one runtime build of $RUNTIME_RELEASE: ${RUNTIME_VERSION:-none}"
fi
if on "test -f /usr/lib/tilo-runtime/$RUNTIME_VERSION/bundle.toml"; then
  ok "/usr/lib/tilo-runtime/$RUNTIME_VERSION/bundle.toml is present"
else
  bad "no bundle at /usr/lib/tilo-runtime/$RUNTIME_VERSION/ — every packaged app
      declaring tilo-runtime/$RUNTIME_VERSION fails at launch with RuntimeBundleMissing"
fi
if on "tilo-runtime-bundle verify /usr/lib/tilo-runtime/$RUNTIME_VERSION" >/dev/null 2>&1; then
  ok "the baked runtime bundle verifies"
else
  bad "tilo-runtime-bundle verify failed on /usr/lib/tilo-runtime/$RUNTIME_VERSION:
$(on "tilo-runtime-bundle verify /usr/lib/tilo-runtime/$RUNTIME_VERSION 2>&1" | head -3 | sed 's/^/      /')"
fi

# --- 4. the package manager is usable on the running system ------------------
for t in app tilo-app-package; do
  if on "command -v $t" >/dev/null 2>&1; then
    ok "$t is on PATH"
  else
    bad "$t is not on PATH — the only apps this machine could ever have are the
        ones the image shipped"
  fi
done
# On PATH is not the same as working. `list` reads the same registry the
# launcher does and exercises the store code path.
if on 'app list' >/dev/null 2>&1; then
  ok "app list succeeds against the real store"
else
  bad "app list failed:
$(on 'app list 2>&1' | head -5 | sed 's/^/      /')"
fi

# The ergonomic commands are part of the image contract, not development-only
# binaries. Exercise both aliases and the super-command before asking the
# sandbox runtime to broker them.
for t in app store tilo system; do
  if on "command -v $t" >/dev/null 2>&1 && on "$t --help" >/dev/null 2>&1; then
    ok "$t is installed and its command help works"
  else
    bad "$t is missing or unusable on the booted image"
  fi
done
if on 'tilo app --help' >/dev/null 2>&1 \
   && on 'tilo store --help' >/dev/null 2>&1 \
   && on 'tilo system --help' >/dev/null 2>&1; then
  ok "the tilo super-command discovers both providers"
else
  bad "tilo cannot discover its app/store/system provider commands"
fi

# --- 4b. a build linked against another runtime is refused, not installed ---
# The field failure this guards: registry builds linked against a different
# Rust libstd than the image's runtime were installed over the system apps,
# and every one then died at exec. Repack a shipped app as if it had been
# linked against another runtime build and install it into a scratch store
# (nothing on the subject machine changes): the installer must refuse it and
# say how to get the runtime it needs.
refusal="$(on 'set -e
scratch=$(mktemp -d); trap "rm -rf \"$scratch\"" EXIT
pkg=$(sed -n "s|^manifest_path = \"\(.*\)/manifest.toml\"\$|\1|p" '"$STORE"'/registry.toml | head -1)
payload=$(sed -n "s|^payload_root = \"\(.*\)\"\$|\1|p" '"$STORE"'/registry.toml | head -1)
tilo-runtime-bundle key generate --out "$scratch/id.json" >/dev/null
key=$(tilo-runtime-bundle key pubkey --identity "$scratch/id.json")
sed -e "s|^\(identity *= *\)\"ed25519:[0-9a-fA-F]*\"|\1\"ed25519:$key\"|" \
    -e "s|^runtime *= *\"tilo-runtime/\([0-9.]*\)+native\.[0-9a-f]*\"|runtime = \"tilo-runtime/\1+native.00000000000000000000000000000000\"|" \
    "$pkg/manifest.toml" > "$scratch/manifest.toml"
grep -q "+native.00000000000000000000000000000000" "$scratch/manifest.toml"
tilo-app-package pack --manifest "$scratch/manifest.toml" --payload "$payload" \
    --identity "$scratch/id.json" --output "$scratch/other.tapp" >/dev/null
if TILO_APPS_DATA_DIR="$scratch/apps" XDG_DATA_HOME="$scratch/data" \
   XDG_CONFIG_HOME="$scratch/config" HOME="$scratch" \
   app install "$scratch/other.tapp" --allow-self-signed 2>&1; then
  echo INSTALLED
fi' 2>&1)"
missing="tilo-runtime/$RUNTIME_RELEASE+native.00000000000000000000000000000000"
if ! grep -q INSTALLED <<<"$refusal" &&
   grep -Fq "$missing" <<<"$refusal" &&
   grep -Fq "Install the runtime package" <<<"$refusal"; then
  ok "an app linked against another runtime build is refused with the way to fetch it"
else
  bad "expected a refusal naming $missing and how to install it:
$(printf '%s\n' "$refusal" | tail -5 | sed 's/^/      /')"
fi

# --- 5. the confined shell runtime the Terminal's sessions run in -----------
# Terminal's engine asks this socket for every shell; without it Terminal
# opens no shell.
if on 'test -x /usr/libexec/tilo-ush'; then
  ok "/usr/libexec/tilo-ush is installed"
else
  bad "/usr/libexec/tilo-ush is missing — Terminal opens no shell"
fi
if on 'uid=$(id -u)
    socket=/run/tilo-ush/$uid/ush.sock
    local_name="${XDG_RUNTIME_DIR:-/run/user/$uid}/tilo/services/ush.sock"
    test -S "$socket" && test "$socket" -ef "$local_name" &&
      test "$(stat -c "%u:%G:%a" "$socket")" = "$uid:tilo-shell:660" &&
      test "$(stat -c "%u:%G:%a" "/run/tilo-ush/$uid")" = "$uid:tilo-shell:2710"'; then
  ok "the login and device daemon reach one shell listener with no access for other users"
else
  bad "no ush socket at \$XDG_RUNTIME_DIR/tilo/services/ush.sock; tilo-ush.service says:
$(on 'systemctl --user status tilo-ush.service 2>&1' | head -8 | sed 's/^/      /')"
fi

if on 'test "$(readlink -e /usr/bin/ush)" = /usr/libexec/tilo-ush'; then
  ok "ush is available on PATH through the confined runtime"
else
  bad "ush is missing from PATH or does not use the confined runtime"
fi

# Run in Terminal's workspace shell. A fresh ush process over SSH has no
# Terminal session and cannot speak for the app. The update check opens
# the window first. A standalone run can open one itself.
terminal_help() {
  if ! on 'tilo ls terminal' | grep -E '^#run ' >/dev/null; then
    on 'tilo open so.tilo.terminal' || return 1
    local deadline=$((SECONDS + 30))
    until on 'tilo ls terminal' | grep -E '^#run ' >/dev/null; do
      ((SECONDS < deadline)) || return 1
      sleep 1
    done
  fi
  # Ask separately so an alias cannot pass on another command's output.
  # The workspace shell shows examples under Usage and store aliases app.
  local name answer
  for name in app store tilo system; do
    answer=$(on "timeout 60 tilo do terminal#run 'command=$name --help' --json") || return 1
    python3 -c 'import json, sys
name = sys.argv[1]
answer = json.load(sys.stdin)
run = answer.get("result") or {}
if answer.get("status") != "ok" or run.get("exit") != 0:
    sys.exit(f"Terminal could not run {name} --help")
usage = " ".join(run.get("output", "").split())
program = "app" if name == "store" else name
if f"Usage: {program} " not in usage:
    sys.exit(f"Terminal did not show usage for {name}: {usage[:160]}")' "$name" <<<"$answer" || return 1
  done
}

if terminal_help; then
  ok "the sandboxed Terminal exposes discoverable app and system commands"
else
  bad "the sandboxed Terminal cannot discover its brokered management commands"
fi

# --- 6. the collaborative filesystem is mounted ------------------------------
if on 'mountpoint -q /var/workspace'; then
  ok "/var/workspace is a mountpoint"
else
  bad "/var/workspace is not mounted; fs.service says:
$(on 'systemctl status fs.service 2>&1' | head -10 | sed 's/^/      /')"
fi

exit "$fail"
