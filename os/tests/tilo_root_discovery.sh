#!/bin/bash
set -euo pipefail
repo="$(cd "$(dirname "$0")/../.." && pwd)"
work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT
if [ -n "${TILO_CRYPTO_BIN:-}" ]; then
  crypto="$TILO_CRYPTO_BIN"
else
  cargo build --quiet --manifest-path "$repo/Cargo.toml" -p tilo-crypto
  crypto="${CARGO_TARGET_DIR:-$repo/target}/debug/tilo-crypto"
fi
mkdir -p "$work/dev/disk/by-partuuid" "$work/run" "$work/bin"
touch "$work/dev/esp" "$work/dev/tilo-root" "$work/dev/tilo-root-2" "$work/dev/linux-root" \
  "$work/dev/staging-root" "$work/dev/staging-root-2" "$work/dev/removable-root"
ln -s ../../esp "$work/dev/disk/by-partuuid/11111111-2222-3333-4444-555555555555"
esp_type=c12a7328-f81f-11d2-ba4b-00a0c93ec93b
tilo_type=7a2e8d75-3f01-4e5a-b2c9-51f6ed90b8ab
staging_type=d4c4daf6-f72c-43ee-b8e3-5ba32550311d
linux_type=0fc63daf-8483-4772-8e79-3d69d8477de4

# Fixture lsblk: the boot ESP's parent disk is TILO_ROOT_TEST_DISK and its
# partitions are TILO_ROOT_TEST_PARTS, space-separated NAME:PARTTYPE pairs.
# As the real one, it has a partition's type from udev's database, so the type
# reads as empty until udev has initialized that partition: the fixture udevadm
# below initializes exactly the devices `udevadm wait --initialized=yes` names.
cat >"$work/bin/lsblk" <<'EOF'
#!/bin/bash
case "$*" in
  *PKNAME*) echo "$TILO_ROOT_TEST_DISK" ;;
  *NAME,TYPE,PARTTYPE*)
    printf '%s disk\n' "$TILO_ROOT_DEVROOT/$TILO_ROOT_TEST_DISK"
    for part in $TILO_ROOT_TEST_PARTS; do
      dev="$TILO_ROOT_DEVROOT/${part%%:*}" type=""
      grep -qxF "$dev" "$TILO_TEST_UDEV_DB" 2>/dev/null && type="${part#*:}"
      printf '%s part %s\n' "$dev" "$type"
    done ;;
  *NAME,TYPE*)
    printf '%s disk\n' "$TILO_ROOT_DEVROOT/$TILO_ROOT_TEST_DISK"
    for part in $TILO_ROOT_TEST_PARTS; do
      printf '%s part\n' "$TILO_ROOT_DEVROOT/${part%%:*}"
    done ;;
esac
EOF
cat >"$work/bin/udevadm" <<'EOF'
#!/bin/bash
[ "$1" = settle ] && exit 0
[ "$1" = wait ] && [ "$2" = --initialized=yes ] && [ "$3" = -- ] || exit 64
shift 3
printf '%s\n' "$@" >>"$TILO_TEST_UDEV_DB"
EOF
cat >"$work/bin/cryptsetup" <<'EOF'
#!/bin/bash
exit 1
EOF
cat >"$work/bin/signature-check" <<'EOF'
#!/bin/bash
echo 'signature 1'
exit 0
EOF
cat >"$work/bin/signature-check-fail" <<'EOF'
#!/bin/bash
exit 1
EOF
chmod +x "$work/bin/"*
printf 'root=tilo-auto rw composefs=abc quiet\n' >"$work/installed-cmdline"
printf 'root=tilo-auto rw composefs=abc quiet tilo.install\n' >"$work/live-cmdline"

# discover KIND DISK PARTS...: resolve with the installed or live command line.
discover() {
  local kind="$1" disk="$2"
  shift 2
  rm -rf "$work/run/tilo-root" "$work/udev-db"
  env TILO_ROOT_LOADER_PARTUUID=11111111-2222-3333-4444-555555555555 \
    TILO_ROOT_CMDLINE_FILE="$work/$kind-cmdline" \
    TILO_ROOT_TEST_DISK="$disk" TILO_ROOT_TEST_PARTS="$*" \
    TILO_ROOT_DEVROOT="$work/dev" TILO_ROOT_RUNTIME="$work/run" \
    TILO_ROOT_LSBLK="$work/bin/lsblk" TILO_ROOT_CRYPTSETUP_PROBE="$work/bin/cryptsetup" \
    TILO_ROOT_UDEVADM="$work/bin/udevadm" TILO_TEST_UDEV_DB="$work/udev-db" \
    TILO_ROOT_ALLOW_NONBLOCK=1 "$repo/os/usr/libexec/tilo-root-discover"
}
# expect_root NAME KIND DISK PARTS...: the resolver selects exactly NAME.
expect_root() {
  local name="$1"
  shift
  discover "$@"
  test "$(cat "$work/run/tilo-root/source")" = "$work/dev/$name"
  test "$(readlink "$work/run/tilo-root/device")" = "$work/dev/$name"
}
# expect_refusal PATTERN KIND DISK PARTS...: the resolver fails closed.
expect_refusal() {
  local pattern="$1"
  shift
  if discover "$@" 2>"$work/error"; then
    echo "resolver accepted: $*" >&2; exit 1
  fi
  if ! grep -q "$pattern" "$work/error"; then
    cat "$work/error" >&2; exit 1
  fi
  test ! -e "$work/run/tilo-root/source"
}

esp="esp:$esp_type"
expect_root tilo-root installed disk0 "$esp" "linux-root:$linux_type" "tilo-root:$tilo_type"
expect_root tilo-root installed disk0 "$esp" "tilo-root:${tilo_type^^}"
echo 'ok: foreign Linux roots are ignored; the same-disk Tilo root is selected'

# The partition types are read only once udev has initialized every partition
# of the ESP's disk, not just the ESP whose link was found.
expect_root tilo-root installed disk0 "$esp" "linux-root:$linux_type" "tilo-root:$tilo_type"
printf '%s\n' "$work/dev/esp" "$work/dev/linux-root" "$work/dev/tilo-root" >"$work/expected-udev-db"
cmp "$work/expected-udev-db" "$work/udev-db"
echo 'ok: the root is looked for once udev has initialized every partition of the boot ESP disk'

expect_refusal 'expected exactly one Tilo root.*found 2' installed disk0 \
  "$esp" "tilo-root:$tilo_type" "tilo-root-2:$tilo_type"
echo 'ok: duplicate same-disk Tilo roots fail closed'

# A USB-free install leaves the staging ESP and root beside the new Tilo root
# until the installed system reclaims them. The installed UKI never sees them.
expect_root tilo-root installed disk0 "$esp" "linux-root:$linux_type" \
  "tilo-root:$tilo_type" "staging-esp:$esp_type" "staging-root:$staging_type"
expect_refusal 'expected exactly one Tilo root.*found 0' installed disk0 \
  "$esp" "staging-root:$staging_type"
echo 'ok: the installed UKI never boots a staging root'

# The staged live installer boots its own staging root, also when an earlier
# attempt already created the Tilo root it installs into.
expect_root staging-root live disk0 "$esp" "linux-root:$linux_type" "staging-root:$staging_type"
expect_root staging-root live disk0 "$esp" "tilo-root:$tilo_type" "staging-root:${staging_type^^}"
expect_refusal 'expected exactly one Tilo staging root.*found 2' live disk0 \
  "$esp" "staging-root:$staging_type" "staging-root-2:$staging_type"
echo 'ok: the live installer boots its staging root and refuses two of them'

# A live medium carries its own Tilo root and no staging root.
expect_root removable-root live removable0 "$esp" "removable-root:$tilo_type"
expect_refusal 'expected exactly one Tilo root.*found 0' live disk0 "$esp" "linux-root:$linux_type"
echo 'ok: a live medium boots its own Tilo root'

# A boot ESP on another disk must never authorize the first disk's Tilo root:
# only the partitions of the ESP's parent disk are candidates.
expect_root removable-root installed removable0 "$esp" "removable-root:$tilo_type"
echo 'ok: root authority follows the boot ESP physical disk, not disk enumeration order'

rm -f "$work/installed-cmdline"
expect_refusal 'could not read the kernel command line' installed disk0 "$esp" "tilo-root:$tilo_type"
echo 'ok: an unreadable kernel command line fails closed'

printf 'root=tilo-auto quiet\n' >"$work/cmdline"
: >"$work/initrd-release"
# A generator is run with systemd's normal, early and late directories.
root_generator() {
  local dirs="$1" release="$2"
  mkdir -p "$dirs/normal" "$dirs/early" "$dirs/late"
  TILO_ROOT_CMDLINE_FILE="$work/cmdline" TILO_ROOT_INITRD_RELEASE="$release" \
    "$repo/os/usr/lib/systemd/system-generators/tilo-root-generator" \
    "$dirs/normal" "$dirs/early" "$dirs/late"
}
fstab_generator() {
  local dirs="$1"
  mkdir -p "$dirs/normal" "$dirs/early" "$dirs/late"
  : >"$work/fstab"
  SYSTEMD_PROC_CMDLINE="$(cat "$work/cmdline")" SYSTEMD_IN_INITRD=1 SYSTEMD_LOG_LEVEL=err \
    SYSTEMD_FSTAB="$work/fstab" SYSTEMD_SYSROOT_FSTAB="$work/fstab" \
    /usr/lib/systemd/system-generators/systemd-fstab-generator \
    "$dirs/normal" "$dirs/early" "$dirs/late"
}
# The unit file systemd loads: the first on its unit path, where the early
# directory comes before the normal one and the late one comes last.
loaded() {
  local dir
  for dir in early normal late; do
    [ -e "$1/$dir/$2" ] && { printf '%s\n' "$1/$dir/$2"; return 0; }
  done
  return 1
}
root_generator "$work/generator" "$work/initrd-release"
grep -q 'What=/run/tilo-root/device' "$(loaded "$work/generator" sysroot.mount)"
grep -q 'ExecStart=/usr/libexec/tilo-root-discover' \
  "$(loaded "$work/generator" tilo-root-discover.service)"
grep -qx 'RemainAfterExit=yes' "$(loaded "$work/generator" tilo-root-discover.service)"
echo 'ok: target-independent initrd units generated'

# systemd runs its generators alongside, and systemd-fstab-generator makes a
# sysroot.mount of its own out of root=tilo-auto (What=tilo-auto) in the normal
# directory. Whichever order the two run in, and were they to run at once, no
# file is written by both, and the root's units are the ones systemd loads.
[ -x /usr/lib/systemd/system-generators/systemd-fstab-generator ] \
  || { echo 'systemd-fstab-generator is missing; this suite needs systemd' >&2; exit 1; }
[ -z "$(ls -A "$work/generator/normal")" ]
[ -z "$(ls -A "$work/generator/late")" ]
fstab_generator "$work/fstab-only"
grep -qx 'What=tilo-auto' "$work/fstab-only/normal/sysroot.mount"
for order in fstab-first root-first; do
  dirs="$work/both-$order"
  if [ "$order" = fstab-first ]; then
    fstab_generator "$dirs"; root_generator "$dirs" "$work/initrd-release"
  else
    root_generator "$dirs" "$work/initrd-release"; fstab_generator "$dirs"
  fi
  cmp "$work/fstab-only/normal/sysroot.mount" "$dirs/normal/sysroot.mount"
  cmp "$work/generator/early/sysroot.mount" "$(loaded "$dirs" sysroot.mount)"
  cmp "$work/generator/early/tilo-root-discover.service" \
    "$(loaded "$dirs" tilo-root-discover.service)"
done
echo 'ok: no unit file is shared with systemd-fstab-generator, and the root units win in either order'

# The booted system runs its generators with the same command line; the root is
# already mounted there, and the units must not appear.
root_generator "$work/generator-booted" "$work/no-initrd-release"
[ -z "$(find "$work/generator-booted" -mindepth 2)" ]
echo 'ok: no root discovery units outside the initrd'

# Exercise the encrypted production path with an attach implementation that
# checks the actual options received by systemd-cryptsetup, not a source grep.
# It answers isLuks for every root, and lists a tilo-signin token when the
# test says the root has one.
cat >"$work/bin/encrypted" <<'EOF'
#!/bin/bash
[ "$1" = luksDump ] || exit 0
printf 'LUKS header information\nTokens:\n'
[ "${TILO_TEST_SIGNIN_TOKEN:-0}" = 1 ] && printf '  0: tilo-signin\n\tKeyslot:    1\n'
printf '  1: systemd-tpm2\n\tKeyslot:    0\nDigests:\n'
EOF
cat >"$work/bin/attach" <<'EOF'
#!/bin/bash
[ "$1" = attach ] && [ "$2" = root ] && [ "$4" = - ]
case ",$5," in *,tries=0,*) ;; *) exit 1 ;; esac
expected_timeout="${TILO_TEST_EXPECT_TIMEOUT:-0}"
case ",$5," in *",timeout=$expected_timeout,"*) ;; *) exit 1 ;; esac
case ",$5," in *,password-cache=no,*) ;; *) exit 1 ;; esac
case ",$5," in *,tpm2-device=auto,*) ;; *) exit 1 ;; esac
case ",$5," in *,fido2-device=auto,*) ;; *) exit 1 ;; esac
[ "$LC_ALL" = C ] && [ "$SYSTEMD_LOG_TARGET" = console ]
printf '%s\n' "$5" >"$TILO_TEST_OPTIONS_LOG"
if [ "${TILO_TEST_EXPECT_KEY:-0}" = 1 ]; then
  [ "$(cat "$TILO_ROOT_RUNTIME/cryptsetup-keys.d/root.key")" = derived ] || exit 1
fi
echo attach >>"$TILO_TEST_ORDER_LOG"
if [ "${TILO_TEST_ATTACH_HOLD:-0}" = 1 ] && [ ! -e "$TILO_ROOT_RUNTIME/backed" ]; then
  touch "$TILO_ROOT_RUNTIME/attach-running"
  exec sleep 30
fi
if [ "${TILO_TEST_ATTACH_FAILURE:-0}" = 1 ]; then
  echo 'Fatal device failure' >&2
  exit 2
fi
printf '%s\n' 'Failed to activate with specified passphrase. (Passphrase incorrect?)' >&2
printf '%s\n' 'A normal informational message' >&2
EOF
cat >"$work/bin/plymouth" <<'EOF'
#!/bin/bash
printf '%s\n' "$*" >>"$TILO_TEST_PLYMOUTH_LOG"
EOF
cat >"$work/bin/systemctl" <<'EOF'
#!/bin/bash
printf '%s\n' "$*" >>"$TILO_TEST_ORDER_LOG"
EOF
# A root with a sibling-unlock token: the probe answers yes for exactly it.
cat >"$work/bin/sibling" <<'EOF'
#!/bin/bash
[ "$1" = sibling ] && [ "$2" = probe ] && [ "$3" = "$TILO_ROOT_DEVROOT/tilo-root" ]
EOF
chmod +x "$work/bin/encrypted" "$work/bin/attach" "$work/bin/plymouth" "$work/bin/systemctl" \
  "$work/bin/sibling"
encrypted_discover() {
rm -f "$work/udev-db"
TILO_ROOT_UDEVADM="$work/bin/udevadm" TILO_TEST_UDEV_DB="$work/udev-db" \
TILO_ROOT_LOADER_PARTUUID=11111111-2222-3333-4444-555555555555 \
TILO_ROOT_CMDLINE_FILE="$work/cmdline" TILO_ROOT_TEST_DISK=disk0 \
TILO_ROOT_TEST_PARTS="$esp tilo-root:$tilo_type" \
TILO_ROOT_DEVROOT="$work/dev" TILO_ROOT_RUNTIME="$work/run" \
TILO_ROOT_LSBLK="$work/bin/lsblk" TILO_ROOT_CRYPTSETUP_PROBE="$work/bin/encrypted" \
TILO_ROOT_CRYPTSETUP="$work/bin/attach" TILO_ROOT_UNLOCK="${TILO_TEST_UNLOCK:-true}" \
TILO_ROOT_SIGNIN="${TILO_TEST_SIGNIN:-$work/bin/absent}" \
TILO_ROOT_AUTH="${TILO_TEST_SIBLING:-false}" TILO_ROOT_SYSTEMCTL="$work/bin/systemctl" \
TILO_TEST_ORDER_LOG="$work/order" TILO_TEST_OPTIONS_LOG="$work/options" \
TILO_ROOT_PLYMOUTH="${TILO_TEST_PLYMOUTH:-$work/bin/plymouth}" TILO_TEST_PLYMOUTH_LOG="$work/plymouth-events" \
TILO_ROOT_ALLOW_NONBLOCK=1 "$repo/os/usr/libexec/tilo-root-discover"
}
encrypted_discover
printf '%s\n' 'display-message --text=tilo-unlock-retry' \
  'display-message --text=tilo-unlock-success' >"$work/expected-plymouth-events"
cmp "$work/expected-plymouth-events" "$work/plymouth-events"
test "$(readlink "$work/run/tilo-root/device")" = "$work/dev/mapper/root"
echo 'ok: encrypted root retains token unlock, retries without password caching and forwards only confirmed rejection'
rm -rf "$work/run/tilo-root"
if TILO_TEST_ATTACH_FAILURE=1 encrypted_discover 2>"$work/attach-failure"; then
  echo 'fatal encrypted device failure was swallowed by the log server' >&2
  exit 1
fi
grep -q 'encrypted Tilo root did not unlock' "$work/attach-failure"
test ! -e "$work/run/tilo-root/source"
echo 'ok: fatal attach errors still fail root discovery'

# Without a sibling-unlock token nothing but the attach runs.
test "$(cat "$work/order")" = $'attach\nattach'
echo 'ok: a root without a sibling factor starts no sibling unlock'

# With one, the attempt starts before the prompt and is stopped (and wiped)
# once the volume is open, or when opening it failed.
sibling_unit="tilo-unlock-sibling@$(systemd-escape --path "$work/dev/tilo-root").service"
rm -rf "$work/run/tilo-root" "$work/order" "$work/plymouth-events"
TILO_TEST_SIBLING="$work/bin/sibling" encrypted_discover
printf '%s\n' "start --no-block $sibling_unit" attach "stop $sibling_unit" >"$work/expected-order"
cmp "$work/expected-order" "$work/order"
rm -rf "$work/run/tilo-root" "$work/order"
if TILO_TEST_SIBLING="$work/bin/sibling" TILO_TEST_ATTACH_FAILURE=1 encrypted_discover 2>/dev/null; then
  echo 'fatal encrypted device failure was swallowed with a sibling unlock running' >&2
  exit 1
fi
printf '%s\n' "start --no-block $sibling_unit" attach "stop $sibling_unit" >"$work/expected-order"
cmp "$work/expected-order" "$work/order"
echo 'ok: a sibling unlock runs beside the prompt and is stopped once it is done'

# On a headless image (no Plymouth), sibling unlock uses a bounded attach timeout
# and tilo-root-generator sets FailureAction=reboot so a failed trial boot falls
# back cleanly instead of hanging forever at a console prompt.
TILO_ROOT_PLYMOUTH="$work/bin/plymouth" root_generator "$work/generator-desktop" "$work/initrd-release"
! grep -qx 'FailureAction=reboot' "$(loaded "$work/generator-desktop" tilo-root-discover.service)"
TILO_ROOT_PLYMOUTH="$work/bin/no-such-plymouth" root_generator "$work/generator-headless" "$work/initrd-release"
grep -qx 'FailureAction=reboot' "$(loaded "$work/generator-headless" tilo-root-discover.service)"
rm -rf "$work/run/tilo-root" "$work/order"
TILO_TEST_PLYMOUTH="$work/bin/no-such-plymouth" \
  TILO_TEST_EXPECT_TIMEOUT=600 \
  TILO_TEST_SIBLING="$work/bin/sibling" \
  encrypted_discover
echo 'ok: headless sibling unlock bounds attach timeout and reboots on failure'

# A root people sign in to: the sign-in runs first. When it opens the volume
# the attach consumes its key file, nothing else asks, and the key file is
# gone afterwards; when the person asks for another way in, or nobody can
# sign in, every existing path runs as before.
cat >"$work/bin/signin" <<'EOF'
#!/bin/bash
if [ "$1" = unlock-prompt ]; then
  [ "$2" = --device ] && [ "$3" = "$TILO_ROOT_DEVROOT/tilo-root" ] || exit 64
  echo unlock-prompt >>"$TILO_TEST_ORDER_LOG"
  exit 0
fi
if [ "$1" = other-ways ]; then
  [ "$2" = --device ] && [ "$3" = "$TILO_ROOT_DEVROOT/tilo-root" ] && [ "$4" = --pid ] && [ -n "$5" ]
  if [ "${TILO_TEST_SERVER_EXIT:-0}" = 3 ] && [ ! -e "$TILO_ROOT_RUNTIME/backed" ]; then
    until [ -e "$TILO_ROOT_RUNTIME/attach-running" ]; do sleep 0.01; done
    touch "$TILO_ROOT_RUNTIME/backed"
    echo back >>"$TILO_TEST_ORDER_LOG"
    exit 3
  fi
  # As the agent does: until the attach has ended (its parent collects it
  # only once this returns).
  while state="$(cat "/proc/$5/stat" 2>/dev/null)"; do
    state="${state##*) }"
    case "${state%% *}" in Z|X) break ;; esac
    sleep 0.01
  done
  echo relayed >>"$TILO_TEST_ORDER_LOG"
  exit "${TILO_TEST_SERVER_EXIT:-0}"
fi
[ -e "$TILO_ROOT_RUNTIME/backed" ] && TILO_TEST_SIGNIN_EXIT=0
[ "$1" = --device ] && [ "$2" = "$TILO_ROOT_DEVROOT/tilo-root" ] && [ "$3" = --volume ] && [ "$4" = root ]
echo signin >>"$TILO_TEST_ORDER_LOG"
[ "$TILO_TEST_SIGNIN_EXIT" = 0 ] && printf derived >"$TILO_ROOT_RUNTIME/cryptsetup-keys.d/root.key"
exit "$TILO_TEST_SIGNIN_EXIT"
EOF
cat >"$work/bin/rollback-unlock" <<'EOF'
#!/bin/bash
echo "rollback-unlock $*" >>"$TILO_TEST_ORDER_LOG"
EOF
chmod +x "$work/bin/signin" "$work/bin/rollback-unlock"
rm -rf "$work/run/tilo-root" "$work/order"
TILO_TEST_SIGNIN="$work/bin/signin" TILO_TEST_SIGNIN_EXIT=0 TILO_TEST_EXPECT_KEY=1 \
  TILO_TEST_UNLOCK="$work/bin/rollback-unlock" TILO_TEST_SIBLING="$work/bin/sibling" encrypted_discover
printf '%s\n' unlock-prompt signin attach >"$work/expected-order"
cmp "$work/expected-order" "$work/order"
test ! -e "$work/run/cryptsetup-keys.d/root.key"
test "$(readlink "$work/run/tilo-root/device")" = "$work/dev/mapper/root"
echo 'ok: a person who signs in opens the root with nothing else asked, and no key is left behind'
agent=systemd-ask-password-plymouth
rm -rf "$work/run/tilo-root" "$work/order"
TILO_TEST_SIGNIN="$work/bin/signin" TILO_TEST_SIGNIN_EXIT=2 \
  TILO_TEST_UNLOCK="$work/bin/rollback-unlock" TILO_TEST_SIBLING="$work/bin/sibling" encrypted_discover
printf '%s\n' unlock-prompt signin "rollback-unlock $work/dev/tilo-root root" \
  "start --no-block $sibling_unit" attach "stop $sibling_unit" >"$work/expected-order"
cmp "$work/expected-order" "$work/order"
echo "ok: a root nobody can sign in to keeps every existing unlock path, unchanged"
# Another way in: the same paths, with the volume's questions asked by the
# sign-in screen's agent in place of Plymouth's, which is back afterwards.
for relayed in 0 2; do
  rm -rf "$work/run/tilo-root" "$work/order"
  TILO_TEST_SIGNIN="$work/bin/signin" TILO_TEST_SIGNIN_EXIT=3 TILO_TEST_SERVER_EXIT="$relayed" \
    TILO_TEST_UNLOCK="$work/bin/rollback-unlock" TILO_TEST_SIBLING="$work/bin/sibling" encrypted_discover
  printf '%s\n' unlock-prompt signin "rollback-unlock $work/dev/tilo-root root" \
    "start --no-block $sibling_unit" "stop $agent.path $agent.service" attach relayed "start $agent.path" "stop $sibling_unit" \
    >"$work/expected-order"
  cmp "$work/expected-order" "$work/order"
  test "$(readlink "$work/run/tilo-root/device")" = "$work/dev/mapper/root"
done
echo "ok: other ways in keep every existing unlock path, asked on the boot screen"
# An empty answer there stops that attempt and goes back to signing in.
rm -rf "$work/run/tilo-root" "$work/order" "$work/run/backed" "$work/run/attach-running"
TILO_TEST_SIGNIN="$work/bin/signin" TILO_TEST_SIGNIN_EXIT=3 TILO_TEST_SERVER_EXIT=3 \
  TILO_TEST_ATTACH_HOLD=1 TILO_TEST_UNLOCK="$work/bin/rollback-unlock" \
  TILO_TEST_SIBLING="$work/bin/sibling" encrypted_discover
printf '%s\n' unlock-prompt signin "rollback-unlock $work/dev/tilo-root root" \
  "start --no-block $sibling_unit" "stop $agent.path $agent.service" attach back "stop $sibling_unit" "start $agent.path" \
  signin attach >"$work/expected-order"
cmp "$work/expected-order" "$work/order"
test ! -e "$work/run/cryptsetup-keys.d/root.key"
test "$(readlink "$work/run/tilo-root/device")" = "$work/dev/mapper/root"
rm -f "$work/run/backed" "$work/run/attach-running"
echo "ok: from another way in, an empty answer goes back to signing in"
rm -rf "$work/run/tilo-root" "$work/order"
printf stale >"$work/run/cryptsetup-keys.d/root.key"
TILO_TEST_UNLOCK="$work/bin/rollback-unlock" encrypted_discover
printf '%s\n' "rollback-unlock $work/dev/tilo-root root" attach >"$work/expected-order"
cmp "$work/expected-order" "$work/order"
test ! -e "$work/run/cryptsetup-keys.d/root.key"
echo 'ok: without a sign-in program the root unlocks as before, and its key file goes once it is open'

# Until a root has a sign-in, the volume key goes to uid 0's user keyring for
# the first person's keyslot; once it has one, it never leaves the attach.
link=',link-volume-key=@u::%user:tilo-auth:volume-key'
rm -rf "$work/run/tilo-root" "$work/order"
encrypted_discover
case "$(cat "$work/options")" in *"$link") ;; *) cat "$work/options" >&2; exit 1 ;; esac
rm -rf "$work/run/tilo-root" "$work/order"
TILO_TEST_SIGNIN_TOKEN=1 encrypted_discover
case "$(cat "$work/options")" in *link-volume-key*) cat "$work/options" >&2; exit 1 ;; esac
echo 'ok: the volume key is linked for the first sign-in only while the root has none'


# The install preflight binds both the PCR policy and the exact target UKI to
# the offline authority. A signed policy beside a substituted UKI is refused.
mkdir -p "$work/preflight/predictions"
printf 'deterministic target UKI bytes' >"$work/preflight/tilo-target.efi"
printf '7\n' >"$work/generation"
"$crypto" generate-tpm-authority-key "$work/private.pem" "$work/public.pem"
prediction="$work/preflight/predictions/generation-7.json"
python3 - "$work/message.bin" <<'PY'
import struct, sys
approved = bytes(range(32))
open(sys.argv[1], "wb").write(approved + struct.pack(">Q", 7))
PY
"$crypto" sign-rsa-sha256 "$work/private.pem" "$work/message.bin" "$work/signature.bin"
python3 - "$work/signature.bin" "$prediction" <<'PY'
import base64, json, sys
signature, output = sys.argv[1:]
approved = bytes(range(32))
json.dump({"generation": 7, "pcr_bank": "sha256", "pcrs": [11],
           "approved_policy": base64.b64encode(approved).decode(),
           "signature": base64.b64encode(open(signature, "rb").read()).decode()}, open(output, "w"))
PY
"$crypto" sign-rsa-sha256 "$work/private.pem" \
  "$work/preflight/tilo-target.efi" "$prediction.uki.sig"
TILO_PREFLIGHT_ROOT="$work/preflight" TILO_PREFLIGHT_PUBLIC_KEY="$work/public.pem" \
  TILO_PREFLIGHT_GENERATION="$work/generation" TILO_PREFLIGHT_SKIP_PLATFORM=1 \
  TILO_PREFLIGHT_CRYPTO="$crypto" \
  TILO_PREFLIGHT_SIGNATURE_CHECK="$work/bin/signature-check" \
  "$repo/os/usr/libexec/tilo-verified-boot-install-preflight"
if TILO_PREFLIGHT_ROOT="$work/preflight" TILO_PREFLIGHT_PUBLIC_KEY="$work/public.pem" \
  TILO_PREFLIGHT_GENERATION="$work/generation" TILO_PREFLIGHT_SKIP_PLATFORM=1 \
  TILO_PREFLIGHT_CRYPTO="$crypto" \
  TILO_PREFLIGHT_SIGNATURE_CHECK="$work/bin/signature-check-fail" \
  "$repo/os/usr/libexec/tilo-verified-boot-install-preflight"; then
  echo 'unsigned target UKI passed verified-boot preflight' >&2; exit 1
fi
echo 'ok: unsigned target UKI is rejected before TPM short-PIN enrollment'
printf 'tamper' >>"$work/preflight/tilo-target.efi"
if TILO_PREFLIGHT_ROOT="$work/preflight" TILO_PREFLIGHT_PUBLIC_KEY="$work/public.pem" \
  TILO_PREFLIGHT_GENERATION="$work/generation" TILO_PREFLIGHT_SKIP_PLATFORM=1 \
  TILO_PREFLIGHT_CRYPTO="$crypto" \
  TILO_PREFLIGHT_SIGNATURE_CHECK="$work/bin/signature-check" \
  "$repo/os/usr/libexec/tilo-verified-boot-install-preflight"; then
  echo 'substituted target UKI passed authority preflight' >&2; exit 1
fi
echo 'ok: authority signature binds the exact deterministic target UKI'

# The updater form binds an explicitly-selected staged UKI to exactly one PCR11
# sidecar; changing the declared PCR set must fail even with an otherwise valid
# authority signature.
printf 'deterministic target UKI bytes' >"$work/preflight/tilo-target.efi"
python3 - "$prediction" <<'PY'
import json, sys
p = sys.argv[1]
d = json.load(open(p))
d["pcrs"] = [7]
json.dump(d, open(p, "w"))
PY
# TILO_PREFLIGHT_ROOT keeps ESP discovery from refusing first: the refusal
# must come from the prediction itself.
if TILO_PREFLIGHT_ROOT="$work/preflight" \
  TILO_PREFLIGHT_PUBLIC_KEY="$work/public.pem" TILO_PREFLIGHT_SKIP_PLATFORM=1 \
  TILO_PREFLIGHT_CRYPTO="$crypto" \
  TILO_PREFLIGHT_SIGNATURE_CHECK="$work/bin/signature-check" \
  "$repo/os/usr/libexec/tilo-verified-boot-install-preflight" \
    --uki "$work/preflight/tilo-target.efi" --prediction "$prediction" --generation 7; then
  echo 'PCR7-only release policy passed exact prediction preflight' >&2; exit 1
fi
echo 'ok: PCR7-only prediction is rejected rather than weakening release authorization'

# The generation is inside the signed message: a policy signed for generation 7
# relabelled as 8 fails, as does a sidecar whose fields are not strict base64.
edited_preflight() {
  python3 - "$prediction" "$work/edited.json" "$2" <<'PY'
import json, sys
p, out, edit = sys.argv[1:]
d = json.load(open(p))
d["pcrs"] = [11]
exec(edit)
json.dump(d, open(out, "w"))
PY
  cp "$prediction.uki.sig" "$work/edited.json.uki.sig"
  TILO_PREFLIGHT_ROOT="$work/preflight" TILO_PREFLIGHT_PUBLIC_KEY="$work/public.pem" TILO_PREFLIGHT_SKIP_PLATFORM=1 \
    TILO_PREFLIGHT_CRYPTO="$crypto" \
    TILO_PREFLIGHT_SIGNATURE_CHECK="$work/bin/signature-check" \
    "$repo/os/usr/libexec/tilo-verified-boot-install-preflight" \
      --uki "$work/preflight/tilo-target.efi" --prediction "$work/edited.json" --generation "$1"
}
edited_preflight 7 pass >/dev/null
if edited_preflight 8 'd["generation"] = 8'; then
  echo 'prediction relabelled to another generation passed preflight' >&2; exit 1
fi
if edited_preflight 7 'd["signature"] += "!"'; then
  echo 'prediction with a non-base64 signature passed preflight' >&2; exit 1
fi
echo 'ok: relabelled or malformed predictions are rejected'

# The release ships the installer medium of both architectures.
grep -Fq 'for arch in x86_64 aarch64; do' "$repo/tools/ci/imager-release/assets.sh"
grep -Fq 'tilo-installer-linux-$arch.img.zst' "$repo/tools/ci/imager-release/assets.sh"
# shellcheck source=lib/containerfile.sh
. "$repo/os/tests/lib/containerfile.sh"
containerfile_has_copy "$repo/os/Containerfile" \
  os/usr/lib/bootc/kargs.d/00-root.toml /usr/lib/bootc/kargs.d/00-root.toml
grep -Fq 'root=tilo-auto' "$repo/os/usr/lib/bootc/kargs.d/00-root.toml"
echo 'ok: amd64 and arm64 release media share the target-independent Tilo root contract'
