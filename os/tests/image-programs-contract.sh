#!/usr/bin/env bash
# The image's programs, checked in the composed image (os-image-contracts in t.toml): each one a
# device runs is there and executable, the session and the X11 bridge resolve every library they
# load (a gap is a loader error at the first launch, on a device), the browser engine's runtime
# verifies against its publisher. The image build lays the desktop programs over the finished
# image (os/image/binaries.Containerfile), so nothing inside the build can run these.
#
#   podman run --rm --entrypoint bash -v "$PWD/os/tests:/run/tests:ro" IMAGE \
#       /run/tests/image-programs-contract.sh
set -euo pipefail

for f in /usr/libexec/tilo/tilo-runtime \
    /usr/libexec/tilo-runtime-state-migrate \
    /usr/libexec/tilo-windows-vm-control /usr/libexec/tilo-windows-rail \
    /usr/bin/tilo-session /usr/bin/fs /usr/libexec/tilo/tilo-greeter \
    /usr/libexec/tilo/tilo-installer /usr/libexec/tilo/tilo-launcher /usr/libexec/tilo/tilo-runtime-bundle \
    /usr/bin/app /usr/libexec/tilo/tilo-app-package /usr/libexec/tilo-cli-shim \
    /usr/libexec/tilo-unlock-helper /usr/libexec/tilo-ush \
    /usr/libexec/tilo-projector /usr/libexec/tilo-doubletake \
    /usr/libexec/tilo-doubletake-test-receiver \
    /usr/libexec/tilo-account-credential; do
  [ -e "$f" ] || { echo "$f is not in the image" >&2; exit 1; }
  mode=$(stat -L -c %a "$f")
  [ "$mode" = 755 ] || { echo "$f has mode $mode, not 755" >&2; exit 1; }
done

# Tilo's portal asks what the frontend's access dialogs name by their icon: a frontend that shows
# another icon than those Tilo's tests pin would be asked as a generic dialog unnoticed.
shown="$(grep -aoE '[a-z0-9-]+-symbolic' /usr/libexec/xdg-desktop-portal | sort -u)"
pinned="$(grep -v '^#' "$(dirname "$0")/portal-frontend-icons.txt")"
if [ "$shown" != "$pinned" ]; then
  printf 'the portal frontend shows the icons\n%s\nnot the pinned\n%s\n' "$shown" "$pinned" >&2
  exit 1
fi

missing="$(ldd /usr/bin/tilo-session /usr/bin/xwayland-satellite | awk '/not found/ { print $1 }')"
if [ -n "$missing" ]; then
  printf 'the session or xwayland-satellite has unresolved runtime libraries:\n%s\n' "$missing" >&2
  exit 1
fi

# One daemon account per device, and no second host's setup beside it: a
# server is this image with its daemon's configuration, not another machine.
getent passwd tilo >/dev/null || { echo 'the image carries no daemon account' >&2; exit 1; }
if getent passwd tilo-server >/dev/null 2>&1; then
  echo 'the image carries a second daemon account' >&2
  exit 1
fi
for stale in /usr/lib/systemd/system/tilo-server.service \
    /usr/lib/systemd/system/tilo-server-firstboot.service \
    /usr/libexec/tilo-server-firstboot; do
  [ ! -e "$stale" ] || { echo "$stale is a second host's setup" >&2; exit 1; }
done

# The browser's engine, where the image carries one (TILO_WITH_BROWSER): its runtime bundle,
# signed by the browser runtime's publisher.
for engine in /usr/lib/tilo-runtime/*/lib/chromium; do
  [ -d "$engine" ] || continue
  runtime=${engine%/lib/chromium}
  [ -x "$engine/tilo-chromium-host" ] && [ -s "$engine/libcef.so" ] \
    || { echo "$runtime carries no whole browser engine" >&2; exit 1; }
  /usr/libexec/tilo/tilo-runtime-bundle verify "$runtime" \
    --require-publisher "$(cat /usr/share/tilo/browser-runtime-publisher.hex)"
done

echo "the image's programs are in place and resolve what they load"
