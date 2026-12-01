#!/bin/sh
# Install the Lounge's app packages into a package store, as an image build
# (the Lounge's Containerfile) and the local stack install one into a store at
# its final path. usage: install-apps.sh PACKAGES STORE
#
# PACKAGES holds the signed `.tapp` packages this build carries
# (tools/ci/publish/lounge-apps.sh); each is installed with `app` as
# any person's is, over the same signature. The store records what it installed
# under `.image-packages`, so a store that already holds this build's packages
# is left alone and a newer image replaces the older ones.
#
# TILO_INSTALL names the `app` program (default: beside this script's
# own `bin/`); TILO_RUNTIME_BUNDLE_DIR the runtime bundles the packages run on,
# where they are not at the store's default (/usr/lib/tilo-runtime).
set -eu

usage='usage: install-apps.sh PACKAGES STORE'
packages=${1:?$usage}
store=${2:?$usage}
here=$(cd -- "$(dirname -- "$0")" && pwd)

fail() {
  echo "install-apps: $*" >&2
  exit 1
}

install_bin=${TILO_INSTALL:-}
if [ -z "$install_bin" ]; then
  for candidate in "$here/bin/app" "$here/app"; do
    if [ -x "$candidate" ]; then install_bin=$candidate; break; fi
  done
fi
if [ -z "$install_bin" ]; then
  install_bin=$(command -v app 2>/dev/null || true)
fi
[ -n "$install_bin" ] || fail "no app to install $packages with (set TILO_INSTALL)"
[ -e "$install_bin" ] || fail "$install_bin does not exist"
[ -f "$install_bin" ] || fail "$install_bin is not a file"
if [ ! -x "$install_bin" ]; then
  # A copy taken from a build may arrive without its executable bit, and
  # `--offline-store` writes the store in this process: nothing else is needed.
  chmod +x "$install_bin" 2>/dev/null || true
  [ -x "$install_bin" ] || fail "$install_bin is not executable, and cannot be made so"
fi
[ -d "$packages" ] || fail "no packages to install at $packages"
set -- "$packages"/*.tapp
[ -f "$1" ] || fail "$packages holds no packages"

# The publisher key that signed this build's packages (tools/ci/publish/lounge-apps.sh):
# listed in the store's `system-app-publishers` before `app` runs so Settings
# (`so.tilo.settings`, which asks for `settings.system`) is accepted as the system's own.
publishers=${TILO_APP_PUBLISHERS_FILE:-}
if [ -z "$publishers" ]; then
  for candidate in "$(dirname -- "$packages")/runtime-publishers.txt" \
    /etc/tilo/runtime-bundle-trusted-publishers.txt; do
    if [ -f "$candidate" ]; then publishers=$candidate; break; fi
  done
fi

# What this build ships, as one name: the same store, installed from the same
# packages, is nothing to do again.
stamp=$(cd "$packages" && sha256sum ./*.tapp | sha256sum | cut -d' ' -f1)
if [ -f "$store/.image-packages" ] && [ "$(cat "$store/.image-packages")" = "$stamp" ] \
  && { [ -z "$publishers" ] || [ -f "$store/system-app-publishers" ]; }; then
  echo "install-apps: $store already holds these packages"
  exit 0
fi

mkdir -p "$store"
if [ -n "$publishers" ]; then
  cp "$publishers" "$store/system-app-publishers"
  chmod 0644 "$store/system-app-publishers"
fi
# A package that uses other apps pins their modules and leaves them out, and this store has no
# registry to fetch them from: it installs once the apps it uses are installed. Each pass installs
# what it can; a pass that installs nothing ends the install with the installer's own complaint.
count=$#
log=$(mktemp)
trap 'rm -f "$log"' EXIT
while [ "$#" -gt 0 ]; do
  pending=$#
  for tapp in "$@"; do
    shift
    # A package may name an optional runtime this image does not carry (the
    # Browser's Chromium engine), and installs to say its engine is missing
    # rather than to refuse: the app offers it for download when it runs.
    if ! "$install_bin" --offline-store "$store" install "$tapp" --force --ignore-missing-runtime \
      >"$log" 2>&1; then
      set -- "$@" "$tapp"
    fi
  done
  if [ "$#" -eq "$pending" ]; then
    cat "$log" >&2
    fail "could not install $*"
  fi
done
# The trees are materialised: the installer's staging, content store and
# writer lock serve nothing a launch reads.
rm -rf "$store/tmp" "$store/.lock" "$store/content"
printf '%s\n' "$stamp" > "$store/.image-packages"
echo "install-apps: installed $count packages into $store"
