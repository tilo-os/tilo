#!/usr/bin/env bash
# Fail-closed contract for the collaborative Files stack shipped by Tilo.
#
#   OS_ROOT=/path/to/rootfs ... image   validate an assembled image tree
#   ... runtime [--include-others]     additionally validate the installed,
#                                      booted system and logged-in user session
#
# The image check runs against the assembled image.  Runtime mode is driven
# over SSH by the installed-desktop check (t's os-acceptance-{arch}) after bootc
# installation and graphical login, through `os/dev/vm.sh test`, which copies
# this script and the external AT-SPI client (test tooling the image does not
# ship) into the guest and names their directory in TILO_GUEST_TESTS. The
# Files accessibility scenario is data in the package's signed manifest, not a
# script of its own.
# It intentionally does not turn missing FUSE/session facilities into skips.
set -euo pipefail

mode="${1:-image}"
case "$mode" in
  image|runtime) ;;
  *) echo "usage: $0 [image|runtime [--include-others]]" >&2; exit 2 ;;
esac

root="${OS_ROOT:-/}"
root="${root%/}"
[ -n "$root" ] || root=/

at() {
  if [ "$root" = / ]; then printf '/%s\n' "${1#/}"; else printf '%s/%s\n' "$root" "${1#/}"; fi
}
die() { echo "collaborative-files-image-contract: FAIL: $*" >&2; exit 1; }
require_files_reports() {
  local invocation="$1" needs_fuse_reason="$2"
  [[ "$invocation" =~ ^[0-9a-f]{32}$ && ! "$invocation" =~ ^0+$ ]] \
    || die "cannot identify the running Files service"
  local journal=(-b --no-pager -o cat _SYSTEMD_UNIT=fs.service "_SYSTEMD_INVOCATION_ID=$invocation")
  if [ "$needs_fuse_reason" = yes ]; then
    journalctl "${journal[@]}" | grep -Fx 'Backend: FUSE (native backend unavailable in this build)' \
      || die "/var/workspace is FUSE on a store volume and fs.service logged no reason"
  fi
  journalctl "${journal[@]}" | grep -E '^Capability list from the session: [0-9]+ in force$' \
    || die "the running Files service has not applied the session's access list"
  systemctl is-active --quiet fs.service &&
    [ "$(systemctl show -p InvocationID --value fs.service)" = "$invocation" ] \
    || die "the Files service stopped or changed while checking the mount"
}
require_file() { [ -f "$(at "$1")" ] || die "missing $1"; }
require_exec() { [ -x "$(at "$1")" ] || die "missing or non-executable $1"; }
require_link() { [ -L "$(at "$1")" ] || die "$1 is not enabled"; }
require_mask() {
  [ "$(readlink "$(at "$1")" 2>/dev/null)" = /dev/null ] \
    || die "$1 is not masked"
}
require_line() {
  local file="$1" line="$2"
  grep -Fqx -- "$line" "$(at "$file")" || die "$file lacks exact line: $line"
}
require_text() {
  local file="$1" text="$2"
  grep -Fq -- "$text" "$(at "$file")" || die "$file lacks: $text"
}
require_toml_string() {
  local file="$1" dotted_key="$2" expected="$3"
  python3 - "$(at "$file")" "$dotted_key" "$expected" <<'PY' \
    || die "$file does not declare $dotted_key = $expected"
import pathlib
import sys
import tomllib

value = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
for component in sys.argv[2].split("."):
    if not isinstance(value, dict) or component not in value:
        raise SystemExit(1)
    value = value[component]
raise SystemExit(0 if value == sys.argv[3] else 1)
PY
}

echo "== collaborative Files shipped-image contract ($mode) =="

# Executables and the host FUSE prerequisite must be in the immutable image.
for path in /usr/bin/fs /usr/libexec/tilo/tilo-launcher \
            /usr/libexec/tilo/tilo-runtime \
            /usr/bin/app /usr/libexec/tilo/tilo-runtime-bundle \
            /usr/bin/fusermount3 /usr/bin/cage \
            /usr/libexec/tilo-session /usr/bin/tilo-session \
            /usr/libexec/tilo-account-credential \
            /usr/libexec/tilo-flight-recorder /usr/libexec/tilo-session-report \
            /usr/bin/dbus-update-activation-environment; do
  require_exec "$path"
done
require_file /etc/fuse.conf
for sleep_unit in systemd-suspend systemd-hibernate systemd-hybrid-sleep \
                  systemd-suspend-then-hibernate; do
  require_line "/etc/systemd/system/$sleep_unit.service.d/20-tilo-freeze-user-sessions.conf" \
    "Environment=SYSTEMD_SLEEP_FREEZE_USER_SESSIONS=1"
done
require_file /usr/lib/systemd/system/fs.service
require_file /usr/lib/systemd/system/tilo-fs-start.timer
require_file /usr/lib/systemd/system/fs-identity.path
# The files service is the person's session's: one starter, which hands its connection to the
# person's own API. A unit that starts it beside the session would be a second owner of the
# mounts and the control socket.
[ ! -e /usr/lib/systemd/user/tilo-fs-cloud.service ] \
  || die "the files service has a unit apart from the person's session"
require_file /usr/lib/systemd/user/tilo-graphical-session.target
require_file /usr/share/tilo/selinux/tilo-base.cil
require_file /usr/share/wayland-sessions/tilo-session.desktop
# The greeter offers the native session a login starts, and nothing else. Any
# other entry, from a package the base pulls in or from a shell this image no
# longer ships, would be offered at every login too.
sessions="$(cd "$(at /usr/share)" && find wayland-sessions xsessions -name '*.desktop' 2>/dev/null | sort | tr '\n' ' ')"
[ "$sessions" = "wayland-sessions/tilo-session.desktop " ] \
  || die "login sessions are not exactly the native session: ${sessions:-none}"
require_file /usr/lib/tmpfiles.d/tilo.conf
require_file /usr/share/tilo/fs-capabilities.json

# AccessKit's provider requests org.a11y.Bus from the session bus. Keep the
# daemon package explicit: a tree-only smoke must never pass merely because a
# browser happened to pull it in transitively.
if [ "$root" = / ]; then
  rpm -q at-spi2-core >/dev/null 2>&1 || die "at-spi2-core is not installed"
else
  require_file /usr/share/dbus-1/services/org.a11y.Bus.service
fi

# The system host and the account service must be enabled, not merely copied.
require_link /etc/systemd/system/timers.target.wants/tilo-fs-start.timer
require_link /etc/systemd/system/timers.target.wants/tilo-growfs-sysroot.timer
require_link /etc/systemd/system/multi-user.target.wants/fs-identity.path
[ ! -e /etc/systemd/user/graphical-session.target.wants/tilo-fs-cloud.service ] \
  || die "the files service is wanted by the graphical session beside the person's session"
require_file /usr/lib/systemd/system/tilo-growfs-sysroot.service
require_file /usr/lib/systemd/system/tilo-growfs-sysroot.timer
require_file /usr/lib/systemd/system/systemd-growfs-root.service.d/10-tilo-composefs.conf
if [ -L "$(at /etc/systemd/system/systemd-growfs-root.service)" ] \
   && [ "$(readlink "$(at /etc/systemd/system/systemd-growfs-root.service)")" = /dev/null ]; then
  die "systemd-growfs-root.service is masked; its composefs layout drop-in cannot apply"
fi
require_line /usr/lib/systemd/system/tilo-growfs-sysroot.service "ConditionPathIsMountPoint=/sysroot"
require_line /usr/lib/systemd/system/tilo-growfs-sysroot.service "ExecStart=/usr/bin/sh -c 'mount -o remount,rw /sysroot && exec /usr/lib/systemd/systemd-growfs /sysroot'"
require_line /usr/lib/systemd/system/tilo-growfs-sysroot.timer "Unit=tilo-growfs-sysroot.service"
require_line /usr/lib/systemd/system/tilo-growfs-sysroot.timer "OnBootSec=5s"
require_line /usr/lib/systemd/system/systemd-growfs-root.service.d/10-tilo-composefs.conf "ConditionPathIsMountPoint=!/sysroot"

# Keep the unit/launcher protocol literal and paths tied together.  Exact-line
# checks catch a continuation accidentally being dropped from ExecStart.
require_text /usr/lib/systemd/system/fs.service "/usr/bin/fs serve --mount-point /var/workspace --cache-dir /var/cache/quick-fs"
require_text /usr/lib/systemd/system/fs.service "--acl /var/lib/tilo/fs/capabilities.json --member person:local"
require_line /usr/lib/systemd/system/fs.service "ConditionPathExists=/dev/fuse"
require_line /usr/lib/systemd/system/fs.service "ConditionDirectoryNotEmpty=/var/lib/tilo/device/certs"
# The daemon unmounts itself on systemd's SIGTERM; an ExecStop= naming
# fusermount3 fails every stop with 203/EXEC (init_t may not execute it).
if cat "$root/usr/lib/systemd/system/fs.service" "$root"/usr/lib/systemd/system/fs.service.d/*.conf 2>/dev/null \
    | grep -Eq '^ExecStop=.*fusermount'; then
  die "fs.service stops through fusermount3, which systemd cannot execute under SELinux"
fi
# The FUSE mount (or Tier 1 bind) must reach the host: no directive that
# gives the service its own mount namespace, in the unit or a drop-in.
if cat "$root/usr/lib/systemd/system/fs.service" "$root"/usr/lib/systemd/system/fs.service.d/*.conf 2>/dev/null \
    | grep -Eq '^(PrivateIPC|PrivateTmp|PrivateDevices|PrivateMounts|PrivateUsers|ProtectSystem|ProtectHome|ProtectKernelTunables|ProtectKernelModules|ProtectKernelLogs|ProtectControlGroups|ProtectProc|ReadOnlyPaths|ReadWritePaths|InaccessiblePaths|TemporaryFileSystem|BindPaths|BindReadOnlyPaths|MountFlags)='; then
  die "fs.service gets a private mount namespace, so /var/workspace would never reach the host"
fi
# The store volume: prepared before the daemon, which serves FUSE unless
# the preparation announced a mounted store.
require_exec /usr/libexec/tilo-store-volume
require_file /usr/lib/systemd/system/tilo-store-volume.service
require_file /usr/lib/systemd/system/tilo-store-loop.service
require_line /usr/lib/systemd/system/fs.service "ExecStopPost=-/usr/bin/umount --lazy /var/workspace"
require_line /usr/lib/systemd/system/fs.service "Wants=tilo-store-volume.service var-lib-tilo-store.mount tilo-runtime.service"
require_line /usr/lib/systemd/system/fs.service "After=tilo-store-volume.service var-lib-tilo-store.mount tilo-runtime.service"
require_line /usr/lib/systemd/system/fs.service "Environment=TILO_FS_BACKEND_ARGS=--backend=fuse"
require_line /usr/lib/systemd/system/fs.service "EnvironmentFile=-/run/tilo-store/fs.env"
require_line /usr/lib/systemd/system/fs.service "    \$TILO_FS_BACKEND_ARGS"
require_line /usr/lib/systemd/system/tilo-store-volume.service "ExecStart=/usr/libexec/tilo-store-volume ensure"
require_line /usr/lib/systemd/system/tilo-store-volume.service "Before=fs.service"
require_line /usr/lib/systemd/system/tilo-store-volume.service "RuntimeDirectory=tilo-store"
require_line /usr/lib/systemd/system/tilo-store-loop.service "ExecStart=/usr/libexec/tilo-store-volume attach"
require_line /usr/lib/systemd/system/fs-identity.path "PathChanged=/var/lib/tilo/device/certs"
require_line /usr/lib/systemd/system/fs-identity.path "Unit=fs.service"
require_text /usr/lib/systemd/user/tilo-graphical-session.target "Requires=graphical-session-pre.target graphical-session.target"
require_text /usr/lib/systemd/user/tilo-graphical-session.target "PropagatesStopTo=graphical-session.target graphical-session-pre.target"
require_text /usr/share/tilo/selinux/tilo-base.cil "(allow init_t tilo_fs_t (process2 (nnp_transition nosuid_transition)))"
require_line /usr/share/wayland-sessions/tilo-session.desktop "Exec=/usr/libexec/tilo-session --backend drm"
require_line /usr/share/wayland-sessions/tilo-session.desktop "X-Tilo-Session-Default=true"
require_text /usr/libexec/tilo-session '"$SYSTEMCTL" --user start "$SESSION_TARGET"'
require_text /usr/libexec/tilo-session 'readonly COMPOSITOR_BIN=/usr/bin/tilo-session'
require_text /usr/libexec/tilo-session 'run_managed "$compositor_bin" "$@"'
require_text /usr/libexec/tilo-session '"$DBUS_UPDATE" --systemd XDG_CURRENT_DESKTOP XDG_SESSION_TYPE'
require_text /usr/libexec/tilo-session '"$SYSTEMCTL" --user import-environment XDG_CURRENT_DESKTOP XDG_SESSION_TYPE'
require_text /usr/libexec/tilo-session '"$DBUS_UPDATE" --systemd XDG_CURRENT_DESKTOP XDG_SESSION_TYPE'
require_text /usr/libexec/tilo-session '"$SYSTEMCTL" --user import-environment XDG_CURRENT_DESKTOP XDG_SESSION_TYPE'
if grep -Fq -- '--provision-identity' "$(at /usr/libexec/tilo-session)" \
   || grep -Fq -- '--verify-collaboration-identity' "$(at /usr/libexec/tilo-session)"; then
  die "session wrapper must let the trusted native compositor own first-login OOBE"
fi
require_text /usr/lib/tmpfiles.d/tilo.conf "d  /var/workspace"
require_text /usr/lib/tmpfiles.d/tilo.conf "d  /var/cache/quick-fs"
require_text /usr/lib/tmpfiles.d/tilo.conf "C  /var/lib/tilo/fs/capabilities.json"

# Files must be installed through the same registry/payload route the launcher
# consumes.  A loose /usr/bin copy alone does not make it launchable as an app.
registry=/usr/share/tilo-apps/registry.toml
require_file "$registry"
require_text "$registry" 'id = "so.tilo.file-explorer"'
# The image store names each tree by its payload and each signed record by its
# package id, so read where the row points instead of assuming a path.
registry_field() {
  python3 - "$(at "$registry")" "$1" "$2" <<'PY'
import pathlib
import sys
import tomllib

rows = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
for row in rows.get("entry", []):
    if row.get("id") == sys.argv[2]:
        print(row[sys.argv[3]])
        raise SystemExit(0)
raise SystemExit(1)
PY
}
payload="$(registry_field so.tilo.file-explorer payload_root)" \
  || die "registry has no payload root for Files"
manifest="$(registry_field so.tilo.file-explorer manifest_path)" \
  || die "registry has no manifest for Files"
case "$payload" in
  /usr/share/tilo-apps/trees/*) ;;
  *) die "Files payload $payload is outside the system package store" ;;
esac
case "$manifest" in
  /usr/share/tilo-apps/pkgs/*.pkg/manifest.toml) ;;
  *) die "Files manifest $manifest is not the signed record" ;;
esac
require_file "$manifest"
# Files is a tilolang package: its tree is the compiled module, not an ELF
# binary, and the program that draws it is the tilolang runtime's own binary,
# which the package's entrypoint names and the image ships beside the Tilo
# runtime. Read both from the signed record rather than assuming its paths.
for part in app.wasm app.ids surface.json; do
  require_file "$payload/$part"
done
tl_entry="$(python3 - "$(at "$manifest")" <<'PY'
import pathlib
import sys
import tomllib

entry = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))["entrypoint"]
print(entry.get("runtime", ""))
print(entry.get("bin", ""))
PY
)"
tl_runtime="$(sed -n '1p' <<<"$tl_entry")"
tl_bin="$(sed -n '2p' <<<"$tl_entry")"
case "$tl_runtime" in
  tilolang/?*) ;;
  *) die "Files does not run on the tilolang runtime: $tl_runtime" ;;
esac
[ -n "$tl_bin" ] || die "Files' entrypoint names no program in its runtime"
# The launcher finds a runtime bundle by its version alone, under the system
# runtime root (<runtime>/<version>), whatever name the reference carries.
require_exec "/usr/lib/tilo-runtime/${tl_runtime#*/}/$tl_bin"
# The packer serializes a normalized manifest rather than preserving authoring
# whitespace. Validate the installed TOML values, not one formatter's spacing.
require_toml_string "$manifest" package.id "so.tilo.file-explorer"
# The manifest asks for the runtime interface version this image serves, read
# from the image's own declaration (/usr/share/tilo/system-interfaces.toml):
# a hardcoded number here goes stale the moment the interface moves, and then
# every image build fails on a manifest that is in fact correct.
python3 - "$(at "$manifest")" "$(at /usr/share/tilo/system-interfaces.toml)" <<'PY' \
  || die "$manifest does not ask for the runtime interface this image serves"
import pathlib
import sys
import tomllib

manifest = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
interfaces = tomllib.loads(pathlib.Path(sys.argv[2]).read_text(encoding="utf-8"))
served = interfaces["interfaces"]["runtime"]
declared = manifest["sandbox"]["services"]["tilo-fs"]
raise SystemExit(0 if declared == f"optional@{served}" else 1)
PY
# The package names the exact runtime build it links, and the image ships it.
runtime_version="$(python3 - "$(at "$manifest")" <<'PY'
import pathlib, re, sys, tomllib
runtime = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))["package"]["runtime"]
match = re.fullmatch(r"tilo-runtime/(2026\.07\+native\.[0-9a-f]{32})", runtime)
print(match.group(1) if match else "")
PY
)"
[ -n "$runtime_version" ] \
  || die "$manifest does not name the runtime build it links (tilo-runtime/2026.07+native.<digest>)"
# A thin app links the runtime bundle's shared libraries, which the launcher
# puts on its loader path.
require_file "/usr/lib/tilo-runtime/$runtime_version/lib/libruntime_dylib.so"
# Files, Terminal and Settings ship only as packages that update through the
# app registry; a loose copy on the image would be a second, stale build.
# Runtime mode launches the installed payload for the external AT-SPI smoke.
for loose in /usr/bin/file-explorer /usr/bin/terminal /usr/bin/settings; do
  [ ! -e "$(at "$loose")" ] || die "$loose ships outside its package"
done
require_file "/usr/lib/tilo-runtime/$runtime_version/bundle.toml"
require_file /usr/share/tilo/runtime-bundle-publisher.hex
require_file /etc/tilo/runtime-bundle-trusted-publishers.txt

# These checks execute the actual shipped command parsers when validating the
# real root.  Alternate OS_ROOT trees are for offline inspection only.
if [ "$root" = / ]; then
  fs_help="$(/usr/bin/fs --help)" || die "shipped fs --help failed"
  grep -Fq 'serve' <<<"$fs_help" || die "shipped fs lacks serve"
  /usr/libexec/tilo/tilo-launcher --help >/dev/null || die "shipped launcher CLI failed"
  # An image has no device daemon to ask, so the check writes and reads the
  # store in its own process, as the image's own build does.
  TILO_APPS_DATA_DIR=/usr/share/tilo-apps \
    /usr/bin/app --offline-store /usr/share/tilo-apps verify so.tilo.file-explorer >/dev/null \
    || die "installed Files payload failed its recorded integrity check"
  /usr/libexec/tilo/tilo-runtime-bundle verify "/usr/lib/tilo-runtime/$runtime_version" \
    --require-publisher "$(cat /usr/share/tilo/runtime-bundle-publisher.hex)" >/dev/null \
    || die "shipped runtime bundle signature or content check failed"
  # Everything the store volume helper runs, at install and at boot.
  for tool in mkfs.btrfs cryptsetup losetup fallocate chattr blkid findmnt systemd-escape; do
    command -v "$tool" >/dev/null 2>&1 || die "store volume tool $tool is not in the image"
  done
  /usr/libexec/tilo-store-volume plan --disk-bytes 137438953472 --reserved-bytes 1612709888 \
    | grep -q '^STORE_BYTES=[1-9]' || die "shipped store volume helper plans no store on a 128 GiB disk"
fi

if [ "$mode" = runtime ]; then
  [ "$root" = / ] || die "runtime mode requires OS_ROOT=/"
  [ -c /dev/fuse ] || die "/dev/fuse is absent or not a character device"
  systemctl is-enabled --quiet tilo-fs-start.timer || die "tilo-fs-start.timer is not enabled"
  systemctl is-enabled --quiet fs-identity.path || die "fs-identity.path is not enabled"
  systemctl is-active --quiet fs.service || die "fs.service is not active"
  invocation="$(systemctl show -p InvocationID --value fs.service)"
  mountpoint -q /var/workspace || die "/var/workspace is not mounted"
  # The preparation must exit so a later sign-in can run it again.
  [ "$(systemctl show -p Result --value tilo-store-volume.service)" = success ] \
    || die "workspace store preparation failed"
  [ -r /run/tilo-store/fs.env ] || die "the store preparation announced no backend"
  # A mounted FUSE daemon can still be serving nobody if it started before
  # setup and never learned which account owns the workspace.
  [ "$(stat -c %u /var/workspace)" = "$(id -u)" ] && ls -A /var/workspace >/dev/null \
    || die "the signed-in account cannot open its workspace"
  fs_type="$(findmnt -n -o FSTYPE --target /var/workspace)"
  needs_fuse_reason=no
  # A prepared Btrfs store and the workspace mount are distinct. Check
  # the backend reported by this mount, never an earlier run from this boot.
  if grep -Fq -- '--backend=auto' /run/tilo-store/fs.env; then
    [ "$(findmnt -n -o FSTYPE -M /var/lib/tilo/store)" = btrfs ] \
      || die "a store was announced but /var/lib/tilo/store is not a mounted Btrfs volume"
    case "$fs_type" in
      btrfs) ;;
      fuse|fuse.*) needs_fuse_reason=yes ;;
      *) die "/var/workspace type is $fs_type, neither the native tree nor FUSE" ;;
    esac
  else
    case "$fs_type" in fuse|fuse.*) ;; *) die "/var/workspace type is $fs_type without a store, not FUSE" ;; esac
  fi
  # After login the daemon replaces the seed with the session's private
  # list. Check the running daemon applied it without exposing it over SSH.
  acl=/var/lib/tilo/fs/capabilities.json
  [[ -f "$acl" && -s "$acl" && ! -L "$acl" && ! -w "$acl" ]] \
    || die "live ACL is missing, empty, linked or writable by the login user"
  require_files_reports "$invocation" "$needs_fuse_reason"

  # This command is run as the installed login user over SSH, after the
  # graphical login has started its systemd --user manager.
  user_runtime="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
  export XDG_RUNTIME_DIR="$user_runtime"

  # SSH is normally ready before greetd has finished the graphical login.
  # Give the bounded boot transaction time to settle, while still failing
  # closed if it never becomes active.
  for attempt in $(seq 1 60); do
    systemctl --user is-active --quiet tilo-graphical-session.target && break
    sleep 1
  done
  systemctl --user is-active --quiet tilo-graphical-session.target \
    || die "Tilo graphical-session lifecycle target is not active"

  # Unit state and non-empty files are not cryptographic evidence. Require the
  # personal root and every public device-chain artifact, then run the same
  # read-only verifier that checks compositor startup.
  id -nG | tr ' ' '\n' | grep -Fqx tilo-identity \
    || die "login user is not a member of tilo-identity"
  for identity_file in \
    "$HOME/.config/tilo/identity/accounts/$(id -u)"/identity-*.json \
    /var/lib/tilo/user-identity/pubkey.bin; do
    [ -s "$identity_file" ] || die "identity artifact is absent or empty: $identity_file"
  done
  compgen -G '/var/lib/tilo/device/certs/*.bin' >/dev/null \
    || die "identity artifact is absent: no device certificate in /var/lib/tilo/device/certs"
  # Only the device's daemon reads the private key: the person's account is not
  # given it, and signs through the daemon instead.
  if [ -r /var/lib/tilo/device-private/keypair.bin ] \
     || [ -x /var/lib/tilo/device-private ]; then
    die "the login user can reach this device's private key"
  fi
  DBUS_SESSION_BUS_ADDRESS="unix:path=$user_runtime/bus" /usr/bin/tilo-session --verify-collaboration-identity >/dev/null \
    || die "installed collaboration identity chain does not verify"

  # SSH does not inherit the graphical user's display variables. Import only
  # the display and bus values from that same user's systemd manager. The
  # runtime directory is derived from the authenticated SSH uid above.
  manager_env="$(systemctl --user show-environment)"
  for key in DISPLAY DBUS_SESSION_BUS_ADDRESS; do
    value="$(printf '%s\n' "$manager_env" | sed -n "s/^${key}=//p" | head -n 1)"
    [ -n "$value" ] && export "$key=$value"
  done
  [ -n "${DBUS_SESSION_BUS_ADDRESS:-}" ] || die "graphical user D-Bus address is absent"

  # The compositor publishes the authoritative socket name after it has bound
  # the real session socket.  Do not accept a stale SSH/manager variable or an
  # AT-SPI tree rendered without the installed Tilo session.
  display_file="$user_runtime/tilo-session/wayland-display"
  for attempt in $(seq 1 60); do
    [ -s "$display_file" ] && break
    sleep 1
  done
  [ -s "$display_file" ] || die "Tilo compositor did not publish its Wayland display"
  WAYLAND_DISPLAY="$(cat "$display_file")"
  case "$WAYLAND_DISPLAY" in
    wayland-[0-9]*) ;;
    *) die "invalid Tilo Wayland display name: $WAYLAND_DISPLAY" ;;
  esac
  export WAYLAND_DISPLAY
  [ -S "$user_runtime/$WAYLAND_DISPLAY" ] \
    || die "published Tilo Wayland socket is absent"

  # Exercise the installed package the way a user opens it: the session's
  # app palette, driven over AT-SPI, launches it through the launcher, in its
  # sandbox, attached to the session's runtime host. The scenario is the one
  # the package's signed manifest declares, so a renamed control fails here.
  guest_tests="${TILO_GUEST_TESTS:?runtime mode runs through os/dev/vm.sh test, which sets TILO_GUEST_TESTS}"
  "$guest_tests/installed-atspi-apps.sh" scenario so.tilo.file-explorer "${@:2}" \
    || die "installed app AT-SPI scenario failed"
fi

echo "collaborative-files-image-contract: PASS ($mode)"
