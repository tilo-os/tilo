#!/usr/bin/env bash
# The store volume: sizing policy, the configuration it writes, the boot
# decision it hands fs.service, and the unit wiring that orders the daemon
# after it. Runs from a source tree:
#
#   bash os/tests/store_volume.sh
#   bash os/tests/store_volume.sh --owner-only   (fictional accounts, kind=none, stubbed tools)
#
# The unprivileged part always runs. With root (or passwordless sudo) and loop
# devices it also builds a whole-disk encrypted layout on a sparse loop disk
# and an image-backed store on a loop-mounted Btrfs "root", and mounts both
# with the options the installed system uses.
set -uo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
helper="$repo/os/usr/libexec/tilo-store-volume"
encryptor="$repo/os/usr/libexec/tilo-disk-encrypt"
backend="$repo/os/usr/libexec/tilo-install"
fs_unit="$repo/os/usr/lib/systemd/system/fs.service"
volume_unit="$repo/os/usr/lib/systemd/system/tilo-store-volume.service"
signin_path="$repo/os/usr/lib/systemd/system/tilo-store-volume-after-signin.path"
loop_unit="$repo/os/usr/lib/systemd/system/tilo-store-loop.service"
containerfile="$repo/os/Containerfile"
fail=0

ok()  { printf 'ok    %s\n' "$*"; }
bad() { printf 'FAIL  %s\n' "$*" >&2; fail=1; }
exactly_once() { [ "$(grep -Fxc -- "$2" "$1")" -eq 1 ]; }

GIB=$((1024 * 1024 * 1024))
MIB=$((1024 * 1024))
# ESP 512 MiB + /boot 1 GiB + 1 MiB lead-in + 1 MiB backup GPT.
RESERVED=$((512 * MIB + GIB + 2 * MIB))

tmp="$(mktemp -d)" || exit 1
cleanup_steps=()
cleanup() {
  local i
  for ((i = ${#cleanup_steps[@]} - 1; i >= 0; i--)); do
    eval "${cleanup_steps[$i]}" >/dev/null 2>&1 || true
  done
  rm -rf --one-file-system "$tmp" 2>/dev/null \
    || run_root rm -rf --one-file-system "$tmp" 2>/dev/null || true
}
trap cleanup EXIT
run_root() { if [ "$(id -u)" -eq 0 ]; then "$@"; else sudo -n "$@"; fi; }

value_of() { printf '%s\n' "$1" | sed -n "s/^$2=//p"; }

if [ "${1:-}" = --owner-only ]; then
  trap 'rm -rf -- "$tmp"' EXIT
else
# --- whole-disk split ---------------------------------------------------------
check_split() {
  local disk_gib="$1" want_store="$2" out root store usable
  out="$("$helper" plan --disk-bytes $((disk_gib * GIB)) --reserved-bytes "$RESERVED")" \
    || { bad "plan failed for a $disk_gib GiB disk"; return; }
  root="$(value_of "$out" ROOT_BYTES)"
  store="$(value_of "$out" STORE_BYTES)"
  usable=$((disk_gib * GIB - RESERVED))
  if [ $((root + store)) -ne "$usable" ]; then
    bad "$disk_gib GiB: root $root + store $store does not use exactly the $usable usable bytes"
  elif [ "$want_store" = no ] && [ "$store" -ne 0 ]; then
    bad "$disk_gib GiB: a disk this small got a store partition ($store bytes)"
  elif [ "$want_store" = yes ] && [ "$store" -lt $((8 * GIB)) ]; then
    bad "$disk_gib GiB: no store partition of at least 8 GiB ($store bytes)"
  elif [ "$store" -gt 0 ] && [ "$root" -lt $((32 * GIB)) ]; then
    bad "$disk_gib GiB: the root shrank below 32 GiB ($root bytes) to make room for the store"
  elif [ "$store" -gt 0 ] && [ $((root % MIB)) -ne 0 ]; then
    bad "$disk_gib GiB: the root does not end on a MiB boundary ($root bytes)"
  elif [ "$store" -gt 0 ] && [ "$root" -gt $((32 * GIB)) ] && [ $((root - store)) -gt $((2 * MIB)) ]; then
    bad "$disk_gib GiB: a disk with room for both is not split in half (root $root, store $store)"
  else
    ok "$disk_gib GiB disk: root $((root / GIB)) GiB, store $((store / GIB)) GiB"
  fi
}
check_split 32 no
check_split 41 no
check_split 64 yes
check_split 128 yes
check_split 512 yes
check_split 2048 yes

if "$helper" plan --disk-bytes $((10 * GIB)) --reserved-bytes $((20 * GIB)) | grep -qx 'STORE_BYTES=0' \
   && ! "$helper" plan --disk-bytes lots --reserved-bytes 0 >/dev/null 2>&1; then
  ok "plan refuses malformed sizes and handles a disk smaller than its reserve"
else
  bad "plan accepts malformed sizes or mishandles a disk smaller than its reserve"
fi

# --- image on an existing root ------------------------------------------------
check_image() {
  local free_gib="$1" total_gib="$2" want_gib="$3" got
  got="$("$helper" image-size --free-bytes $((free_gib * GIB)) --filesystem-bytes $((total_gib * GIB)) \
    | sed -n 's/^IMAGE_BYTES=//p')"
  if [ "$got" = $((want_gib * GIB)) ]; then
    ok "image on a $total_gib GiB root with $free_gib GiB free: $want_gib GiB"
  else
    bad "image on a $total_gib GiB root with $free_gib GiB free: expected $want_gib GiB, got $got bytes"
  fi
}
check_image 10 100 0      # below the 16 GiB reserve
check_image 30 100 0      # 7 GiB after the reserve: not worth a store
check_image 40 100 12     # (40 - 16) / 2
check_image 200 500 75    # reserve is 10% of 500 GiB
check_image 33 1000 0     # a big, nearly full root keeps its 10%

# --- installer configuration --------------------------------------------------
etc="$tmp/etc"
mkdir -p "$etc/tilo"
printf '# existing comment\nUUID=aaaa / btrfs defaults 0 0\n' > "$etc/fstab"
printf 'other UUID=bbbb none luks\n' > "$etc/crypttab"
head -c 64 /dev/urandom > "$tmp/store.key"
luks=11111111-2222-4333-8444-555555555555
fsu=66666666-7777-4888-9999-aaaaaaaaaaaa
config() {
  "$helper" install-config --etc "$etc" --luks-uuid "$luks" --fs-uuid "$fsu" \
    --key-file "$tmp/store.key" --owner alice >/dev/null
}
if config && config; then
  key="$etc/cryptsetup-keys.d/tilo-store.key"
  if [ "$(stat -c %a "$etc/cryptsetup-keys.d")" = 700 ] && [ "$(stat -c %a "$key")" = 400 ] \
     && cmp -s "$key" "$tmp/store.key"; then
    ok "the store key lands root-only in systemd-cryptsetup's key directory"
  else
    bad "the store key is missing, readable by others or not the formatted key"
  fi
  if exactly_once "$etc/crypttab" "tilo-store UUID=$luks /etc/cryptsetup-keys.d/tilo-store.key luks,discard,no-read-workqueue,no-write-workqueue,nofail" \
     && exactly_once "$etc/crypttab" 'other UUID=bbbb none luks'; then
    ok "crypttab unlocks the store from its key file, once, beside existing entries"
  else
    bad "crypttab lacks the store line, repeats it, or lost an existing entry:"$'\n'"$(cat "$etc/crypttab")"
  fi
  if exactly_once "$etc/fstab" '/dev/mapper/tilo-store /var/lib/tilo/store btrfs noatime,context=system_u:object_r:fusefs_t:s0,nofail,x-systemd.device-timeout=30s 0 0' \
     && exactly_once "$etc/fstab" '# existing comment' \
     && exactly_once "$etc/fstab" 'UUID=aaaa / btrfs defaults 0 0'; then
    ok "fstab mounts the unlocked store nofail at /var/lib/tilo/store, once"
  else
    bad "fstab lacks the store line, repeats it, or lost existing lines:"$'\n'"$(cat "$etc/fstab")"
  fi
  if [ "$(cat "$etc/tilo/store-volume.conf")" = "kind=partition
luks_uuid=$luks
fs_uuid=$fsu
owner=alice" ]; then
    ok "store-volume.conf records the partition and its owner"
  else
    bad "store-volume.conf is not the expected record:"$'\n'"$(cat "$etc/tilo/store-volume.conf")"
  fi
else
  bad "install-config failed"
fi
if ! "$helper" install-config --etc "$etc" --luks-uuid "$luks" --fs-uuid "$fsu" \
       --key-file "$tmp/store.key" --owner 'Robert; rm' >/dev/null 2>&1 \
   && ! "$helper" install-config --etc "$etc" --luks-uuid 'x y' --fs-uuid "$fsu" \
       --key-file "$tmp/store.key" --owner alice >/dev/null 2>&1; then
  ok "install-config refuses malformed owners and UUIDs"
else
  bad "install-config accepts a malformed owner or UUID"
fi

fi

# --- who the local person is ----------------------------------------------------
# A device with several accounts: the person is the account the daemon
# recorded as theirs (`tilo device local-person`), never the greeter's
# configuration, an account count, or an account merely naming the identity.
ensure_env() {
  local root="$1"
  TILO_STORE_ETC="$root/etc" TILO_STORE_RUNTIME="$root/run" \
    TILO_STORE_MOUNT="$root/store" TILO_STORE_IMAGE="$root/image-dir/store.img" \
    TILO_STORE_IDENTITY="$root/identity" TILO_STORE_PASSWD="$root/passwd" \
    TILO_STORE_IDENTITY_TOOL="$root/tilo" \
    TILO_STORE_LOGINCTL="${LOGINCTL_STUB:-/bin/false}" \
    TILO_STORE_SYSTEMCTL="${SYSTEMCTL_STUB:-/bin/false}" "$helper" ensure > "$root/log" 2>&1
}
device_id=61fd5d11de98fe19ddba9ae2149dd14abb8c3c8c72473bb787b0f1552f751241
# A root with accounts ada (1000), bob (1001), cy (1002) and dee (1003), each
# of whose identity registries names the device's identity, and an identity
# tool answering "$2" with status "$3" (no tool when "$3" is "none").
new_root() {
  local root="$tmp/$1" name uid=1000
  mkdir -p "$root/etc/tilo" "$root/image-dir" "$root/identity" "$root/home"
  : > "$root/passwd"
  for name in ada bob cy dee; do
    printf '%s:x:%s:%s::%s:/bin/bash\n' "$name" "$uid" "$uid" "$root/home/$name" >> "$root/passwd"
    mkdir -p "$root/home/$name/.config/tilo/identity"
    printf '{"default_identity": "%s", "identities": {"%s": {"id": "%s"}}}\n' \
      "$device_id" "$device_id" "$device_id" > "$root/home/$name/.config/tilo/identity/registry.json"
    uid=$((uid + 1))
  done
  printf 'svc:x:990:990::%s:/sbin/nologin\n' "$root/home/svc" >> "$root/passwd"
  if [ "${3:-1}" != none ]; then
    printf '#!/bin/bash\n[ "$1" = device ] && [ "$2" = local-person ] && [ "$4" = "%s" ] && [ "$6" = "%s" ] || exit 9\nprintf "%%s\\n" "%s" >&%s\nexit %s\n' \
      "$root/identity" "$root/passwd" "$2" "$([ "${3:-1}" = 0 ] && echo 1 || echo 2)" "${3:-1}" > "$root/tilo"
    chmod 0755 "$root/tilo"
  fi
  printf '%s\n' "$root"
}
fuse_for() { printf 'TILO_FS_BACKEND_ARGS="--backend=fuse --native-owner=%s"' "$1"; }
fuse_line='TILO_FS_BACKEND_ARGS="--backend=fuse"'

r="$(new_root proven "cy 1002:1002" 0)"
printf 'kind=none\n' > "$r/etc/tilo/store-volume.conf"
if ensure_env "$r" && [ "$(cat "$r/run/fs.env")" = "$(fuse_for 1002:1002)" ] && grep -Fq 'kind=none' "$r/log"; then
  ok "of four accounts naming the device's identity, the one proving it holds the key owns the files"
else
  bad "the proven person was not chosen: $(cat "$r/run/fs.env" 2>/dev/null) $(cat "$r/log" 2>/dev/null)"
fi

r="$(new_root configured "cy 1002:1002" 0)"
printf 'kind=none\nowner=dee\n' > "$r/etc/tilo/store-volume.conf"
if ensure_env "$r" && [ "$(cat "$r/run/fs.env")" = "$(fuse_for 1003:1003)" ]; then
  ok "owner= in store-volume.conf names the person outright"
else
  bad "owner= was not honoured: $(cat "$r/run/fs.env" 2>/dev/null) $(cat "$r/log" 2>/dev/null)"
fi

r="$(new_root several "several accounts hold this device's identity: ada, bob" 2)"
printf 'kind=none\n' > "$r/etc/tilo/store-volume.conf"
if ! ensure_env "$r" && [ "$(cat "$r/run/fs.env")" = "$fuse_line" ] \
   && grep -Fq 'several accounts hold' "$r/log" && grep -Fq 'owner=<account>' "$r/log"; then
  ok "two accounts proving they hold the key fail loudly and say what to configure"
else
  bad "two proven holders were guessed between: $(cat "$r/run/fs.env" 2>/dev/null) $(cat "$r/log" 2>/dev/null)"
fi

cat > "$tmp/loginctl" <<'SH'
#!/bin/bash
case "$1 $2" in
  "show-seat seat0") echo c7 ;;
  "show-session c7") echo bob ;;
  *) exit 1 ;;
esac
SH
chmod 0755 "$tmp/loginctl"
r="$(new_root signed-in "no account here proves it holds this device's identity" 1)"
printf 'kind=none\n' > "$r/etc/tilo/store-volume.conf"
if LOGINCTL_STUB="$tmp/loginctl" ensure_env "$r" && [ "$(cat "$r/run/fs.env")" = "$(fuse_for 1001:1001)" ]; then
  ok "claims without a proof are ignored and the person signed in at the login screen owns the files"
else
  bad "the signed-in person was not chosen: $(cat "$r/run/fs.env" 2>/dev/null) $(cat "$r/log" 2>/dev/null)"
fi

# Nobody has proved anything yet. On a first boot the store is prepared before
# the person can sign in — the proof is written by the sign-in — so this is a
# state the preparation succeeds in and reports, not a failed unit: the files
# keep being served by FUSE until the sign-in re-runs the unit.
for tool in 1 none; do
  r="$(new_root "nobody-$tool" "no account here proves it holds this device's identity" "$tool")"
  if ensure_env "$r" && [ "$(cat "$r/run/fs.env")" = "$fuse_line" ] \
     && grep -Fq 'has not signed in yet' "$r/log" \
     && grep -Fq "owner=<account> in $r/etc/tilo/store-volume.conf" "$r/log" \
     && [ ! -e "$r/image-dir/store.img" ]; then
    ok "with no person signed in yet ($tool) the preparation succeeds, says whose sign-in finishes it, and FUSE serves"
  else
    bad "a device waiting for its person was treated as failed ($tool): $(cat "$r/log" 2>/dev/null)"
  fi
done

# A preparation that ran before the sign-in announced FUSE, and the sign-in
# re-runs it. fs.service is up by then, already holding the old answer, so the
# daemon has to restart onto the one the preparation just wrote; the boot-time
# run, which is before fs.service, never restarts it.
cat > "$tmp/systemctl-restart" <<'SH'
#!/bin/bash
printf '%s\n' "$*" >>"$TILO_TEST_SYSTEMCTL_CALLS"
case "$*" in
  'is-active --quiet fs.service') [ "${TILO_TEST_STATE:-active}" = active ] ;;
  'is-active --quiet fs-identity.path') [ "${TILO_TEST_WATCHING:-yes}" = yes ] ;;
  'is-enabled --quiet '*) [ "$3" != "${TILO_TEST_DISABLED:-}" ] ;;
  'show --all -p LoadState -p ActiveState -p ConditionResult -p ConditionTimestampMonotonic -p ActiveEnterTimestampMonotonic fs.service')
    echo "LoadState=${TILO_TEST_LOAD:-loaded}"
    echo "ActiveState=${TILO_TEST_STATE:-active}"
    echo "ConditionResult=${TILO_TEST_CONDITION:-yes}"
    echo "ConditionTimestampMonotonic=${TILO_TEST_WHEN:-91000}"
    echo "ActiveEnterTimestampMonotonic=${TILO_TEST_ENTER:-0}"
    exit "${TILO_TEST_QUERY_EXIT:-0}" ;;
  '--no-block try-restart fs.service') exit 0 ;;
  '--no-block --job-mode=fail start fs.service') exit "${TILO_TEST_QUEUE_EXIT:-0}" ;;
  *) exit 1 ;;
esac
SH
chmod 0755 "$tmp/systemctl-restart"
r="$(new_root after-signin "cy 1002:1002" 0)"
printf 'kind=none\n' > "$r/etc/tilo/store-volume.conf"
mkdir -p "$r/run"
printf '%s\n' "$fuse_line" > "$r/run/fs.env"
if TILO_TEST_SYSTEMCTL_CALLS="$tmp/systemctl.calls" SYSTEMCTL_STUB="$tmp/systemctl-restart" ensure_env "$r" \
   && [ "$(cat "$r/run/fs.env")" = "$(fuse_for 1002:1002)" ] \
   && grep -Fqx -- '--no-block try-restart fs.service' "$tmp/systemctl.calls"; then
  ok "a preparation re-run after the sign-in restarts fs.service onto what it announced"
else
  bad "the sign-in's preparation did not hand its backend to the running daemon: $(cat "$r/log" 2>/dev/null)"
fi
# Nothing changed (the same answer as an earlier run): no restart.
: > "$tmp/systemctl.calls"
if TILO_TEST_SYSTEMCTL_CALLS="$tmp/systemctl.calls" SYSTEMCTL_STUB="$tmp/systemctl-restart" ensure_env "$r" \
   && ! grep -Fq 'try-restart' "$tmp/systemctl.calls"; then
  ok "a preparation that announces what the daemon already runs restarts nothing"
else
  bad "an unchanged backend restarted fs.service"
fi

# The boot attempt was skipped before a certificate existed. The seat can
# already have announced the same owner, so fs.env need not change at sign-in.
check_start() {
  local state=$1 condition=$2 expected=$3
  : > "$tmp/systemctl.calls"
  TILO_TEST_STATE="$state" TILO_TEST_CONDITION="$condition" \
    TILO_TEST_SYSTEMCTL_CALLS="$tmp/systemctl.calls" SYSTEMCTL_STUB="$tmp/systemctl-restart" \
    ensure_env "$r" || return 1
  [ "$(grep -F -- '--no-block' "$tmp/systemctl.calls" || true)" = "$expected" ]
}
# The real local-person command checks the recorded person and their
# certificate path together. Here it reports publication separately from
# the account used to prepare the store.
mv "$r/tilo" "$r/account"
cat > "$r/tilo" <<'SH'
#!/bin/bash
case "${7:-}" in
  '') ;;
  --require-owner-cert) [ "${TILO_TEST_FILED:-no}" = yes ] || exit 1 ;;
  *) exit 1 ;;
esac
exec "$4/../account" "$@"
SH
chmod 0755 "$r/tilo"
start='--no-block --job-mode=fail start fs.service'
if check_start inactive no ''; then
  ok "an account without its own certificate does not start Files"
else
  bad "Files started before provisioning"
fi
export TILO_TEST_FILED=yes
printf 'kind=none\nowner=dee\n' > "$r/etc/tilo/store-volume.conf"
if check_start inactive no ''; then
  ok "a different configured owner does not recover the skipped start"
else
  bad "Files started for the wrong account"
fi
printf 'kind=none\n' > "$r/etc/tilo/store-volume.conf"
if check_start inactive no "$start" \
   && [ "$(cat "$r/run/fs.env")" = "$(fuse_for 1002:1002)" ] \
   && check_start inactive no "$start" \
   && check_start active yes '' && check_start inactive yes '' \
   && check_start failed no '' && check_start activating no '' \
   && check_start deactivating no '' && check_start inactive unknown ''; then
  ok "only a skipped start is recovered after provisioning, even with unchanged owner"
else
  bad "Files did not recover a skipped start or interfered with a running, stopped or failed service"
fi
if TILO_TEST_LOAD=masked check_start inactive no '' \
   && TILO_TEST_WHEN=0 check_start inactive no '' \
   && TILO_TEST_ENTER=6000 check_start inactive no '' \
   && TILO_TEST_QUERY_EXIT=1 check_start inactive no '' \
   && TILO_TEST_DISABLED=tilo-fs-start.timer check_start inactive no '' \
   && TILO_TEST_DISABLED=fs-identity.path check_start inactive no '' \
   && TILO_TEST_WATCHING=no check_start inactive no ''; then
  ok "a disabled trigger, a prior start or an unknown state leaves Files alone"
else
  bad "Files started without an observed first skip and enabled activation"
fi
if TILO_TEST_QUEUE_EXIT=1 check_start inactive no "$start" \
   && grep -Fq 'Could not queue' "$r/log" \
   && [ "$(cat "$r/run/fs.env")" = "$(fuse_for 1002:1002)" ]; then
  ok "a rejected queue request is reported once and leaves the prepared backend intact"
else
  bad "a refused start changed the store or went unreported"
fi
unset TILO_TEST_FILED

# A device that names an owner it cannot use is misconfigured, and that is a
# failure: nothing about a sign-in makes a name that is not an account work.
r="$(new_root misnamed "cy 1002:1002" 0)"
printf 'kind=none\nowner=nosuchaccount\n' > "$r/etc/tilo/store-volume.conf"
if ! ensure_env "$r" && [ "$(cat "$r/run/fs.env")" = "$fuse_line" ] && grep -Fq 'not a regular account' "$r/log"; then
  ok "an owner= that names no account fails loudly"
else
  bad "a misnamed owner did not fail: $(cat "$r/log" 2>/dev/null)"
fi

if [ "${1:-}" = --owner-only ]; then
  exit "$fail"
fi
me="$(id -un)"
if [ "$(id -u)" -ge 1000 ]; then
  r="$(new_root partition-missing "" none)"
  printf 'kind=partition\nowner=ada\n' > "$r/etc/tilo/store-volume.conf"
  if ensure_env "$r" && [ "$(cat "$r/run/fs.env")" = "$(fuse_for 1000:1000)" ] && grep -Fq 'is not mounted' "$r/log" \
     && [ ! -e "$r/image-dir/store.img" ]; then
    ok "a configured partition that did not mount falls back to FUSE without creating an image"
  else
    bad "a missing store partition was papered over: $(cat "$r/log" 2>/dev/null)"
  fi
fi

# --- unit wiring and image contract --------------------------------------------
if exactly_once "$fs_unit" 'Wants=tilo-store-volume.service var-lib-tilo-store.mount tilo-runtime.service' \
   && exactly_once "$fs_unit" 'After=tilo-store-volume.service var-lib-tilo-store.mount tilo-runtime.service' \
   && exactly_once "$fs_unit" 'Environment=TILO_FS_BACKEND_ARGS=--backend=fuse' \
   && exactly_once "$fs_unit" 'EnvironmentFile=-/run/tilo-store/fs.env' \
   && exactly_once "$fs_unit" '    $TILO_FS_BACKEND_ARGS' \
   && exactly_once "$fs_unit" 'ExecStopPost=-/usr/bin/umount --lazy /var/workspace'; then
  ok "fs.service waits for the store and defaults to FUSE unless the store is announced"
else
  bad "fs.service is not ordered after the store or can pick a backend on its own"
fi
if exactly_once "$volume_unit" 'Before=fs.service' \
   && exactly_once "$volume_unit" 'ExecStart=/usr/libexec/tilo-store-volume ensure' \
   && exactly_once "$volume_unit" 'RuntimeDirectory=tilo-store' \
   && exactly_once "$volume_unit" 'ConditionKernelCommandLine=!tilo.install' \
   && ! grep -q '^WantedBy=' "$volume_unit" \
   && grep -Fq 'install -d -m 0755 "$RUNTIME"' "$helper" \
   && grep -Fq 'RUNTIME="${TILO_STORE_RUNTIME:-/run/tilo-store}"' "$helper"; then
  ok "the store is prepared off the login path, before fs.service, into a root-only runtime directory"
else
  bad "tilo-store-volume.service is not a fs.service prerequisite writing to /run/tilo-store"
fi
if exactly_once "$loop_unit" 'ExecStart=/usr/libexec/tilo-store-volume attach' \
   && exactly_once "$loop_unit" 'ExecStop=/usr/libexec/tilo-store-volume detach' \
   && exactly_once "$loop_unit" 'ConditionPathExists=/var/lib/tilo/store.img' \
   && grep -Fq 'x-systemd.requires=tilo-store-loop.service' "$helper" \
   && grep -Fq -- '--direct-io=on' "$helper"; then
  ok "an image-backed store is attached with direct I/O before its mount and detached after it"
else
  bad "the image-backed store's loop device is not tied to its mount"
fi
if grep -Fq 'os/usr/lib/systemd/system/tilo-store-volume.service \' "$containerfile" \
   && grep -Fq 'os/usr/lib/systemd/system/tilo-store-loop.service \' "$containerfile" \
   && grep -Fq 'os/usr/libexec/tilo-store-volume \' "$containerfile"; then
  ok "the image ships the store helper and both units"
else
  bad "the image does not ship the store helper and its units"
fi

# A boot starts the preparation before anyone can sign in, and the first
# sign-in is where the person is set up. So the preparation must not fail for
# waiting, and something must start it again the moment the daemon records the
# person's account — no timer, no polling. The path unit watches that record
# and starts the same preparation; enabled or it never fires.
if [ -r "$signin_path" ] \
   && exactly_once "$signin_path" 'PathChanged=/var/lib/tilo/state/sessions' \
   && ! grep -Eq '^RemainAfterExit=(yes|true|1)$' "$volume_unit" \
   && exactly_once "$signin_path" 'PathChanged=/run/systemd/seats' \
   && exactly_once "$signin_path" 'Unit=tilo-store-volume.service' \
   && exactly_once "$signin_path" 'ConditionKernelCommandLine=!tilo.install' \
   && exactly_once "$signin_path" 'WantedBy=multi-user.target' \
   && grep -Fq 'os/usr/lib/systemd/system/tilo-store-volume-after-signin.path \' "$containerfile" \
   && grep -Fq 'systemctl enable tilo-fs-start.timer fs-identity.path tilo-store-volume-after-signin.path' "$containerfile"; then
  ok "a sign-in writes the proof the prep reads, and re-runs the prep for the person it names"
else
  bad "nothing re-runs the store preparation after the person signs in"
fi
# The waiting state is not a failure: the collection of what to do is a state
# the person's sign-in ends, not a misconfiguration.
if grep -Fq 'The person has not signed in yet, so the workspace has no owner.' "$helper" \
   && grep -Fq 'return 2' "$helper" \
   && grep -Fq 'publish_backend "--backend=fuse${OWNER:+ --native-owner=$OWNER}"' "$helper"; then
  ok "waiting for a sign-in is reported, keeps FUSE serving, and does not fail the unit"
else
  bad "the store preparation fails a boot for waiting on the person"
fi

# The installer's whole-disk layout and the recovery-key binding.
if grep -Fq 'GUID_TILO_STORE=0B6C5D38-8BA9-40AA-A1F6-DCC035F5438D' "$encryptor" \
   && grep -Fq 'size=$((root_bytes / 1048576))MiB, type=$GUID_TILO_ROOT, name="Tilo root"' "$encryptor" \
   && grep -Fq 'type=$GUID_TILO_STORE, name="Tilo store"' "$encryptor" \
   && ! grep -qi '0b6c5d38-8ba9-40aa-a1f6-dcc035f5438d' "$repo/os/usr/libexec/tilo-root-discover" \
   && grep -Fq -- '--new-keyfile "$scratch/recovery" "$store_part"' "$encryptor" \
   && grep -Fq 'ENROL_ARGS+=(--store-part "$STORE_PART" --store-key-file "$STORE_KEY_FILE")' "$backend" \
   && grep -Fq '"$STORE_VOLUME" install-config --etc "$DEPLOY_ETC"' "$backend"; then
  ok "whole-disk installs end with a Tilo-typed store partition the recovery key also opens"
else
  bad "the installer's store partition, its type or its recovery binding is missing"
fi

# --- loopback proofs ------------------------------------------------------------
if [ "$(id -u)" -ne 0 ] && ! sudo -n true >/dev/null 2>&1; then
  printf 'SKIP  loopback store proofs need root or passwordless sudo\n'
  [ "$fail" -eq 0 ] || exit 1
  exit 0
fi
for tool in losetup cryptsetup systemd-cryptenroll mkfs.btrfs sfdisk btrfs; do
  command -v "$tool" >/dev/null 2>&1 || { printf 'SKIP  loopback store proofs need %s\n' "$tool"; exit "$fail"; }
done

# fstab options as mount(8) takes them: without systemd's own and, on a host
# without SELinux (where the kernel rejects it), without the context= label.
option_filter="-e ^nofail\$ -e ^x-systemd\\."
if [ ! -e /sys/fs/selinux/enforce ]; then
  option_filter="$option_filter -e ^context="
  printf 'note  this host has no SELinux; the stores mount without their context= label\n'
fi
mount_options() {
  # shellcheck disable=SC2086  # the filter is a list of grep arguments
  printf '%s\n' "$1" | tr ',' '\n' | grep -v $option_filter | paste -sd, -
}

# 1. Whole disk: prepare, enrol, configure, finish.
truncate -s 64G "$tmp/disk.img"
if ! disk="$(run_root losetup --find --show --partscan "$tmp/disk.img" 2>"$tmp/losetup.err")"; then
  printf 'SKIP  loopback store proofs need a usable loop device (%s)\n' "$(tr '\n' ' ' < "$tmp/losetup.err")"
  exit "$fail"
fi
cleanup_steps+=("run_root losetup -d '$disk'")
install -d -m 0700 "$tmp/keys"
# A loop device is not TYPE disk; wrap only that one lsblk query so prepare's
# whole-disk check stays exercised.
mkdir -p "$tmp/bin"
cat > "$tmp/bin/lsblk" <<SH
#!/bin/sh
if [ "\$#" -eq 3 ] && [ "\$1" = -dno ] && [ "\$2" = TYPE ] && [ "\$3" = '$disk' ]; then
  echo disk
else
  exec /usr/bin/lsblk "\$@"
fi
SH
chmod 0755 "$tmp/bin/lsblk"
cleanup_steps+=("run_root env PATH='$tmp/bin:$PATH' '$encryptor' teardown '$disk' --mnt '$tmp/mnt'")
if prep="$(run_root env PATH="$tmp/bin:$PATH" TILO_STORE_VOLUME="$helper" "$encryptor" prepare "$disk" \
             --mnt "$tmp/mnt" --key-file "$tmp/keys/luks.key" 2>"$tmp/prepare.err")"; then
  store_part="$(value_of "$prep" STORE_PART)"
  store_key="$(value_of "$prep" STORE_KEY_FILE)"
  luks_part="$(value_of "$prep" LUKS_PART)"
  types="$(run_root sfdisk --json "$disk" | python3 -c 'import json,sys; print(" ".join(p["type"].lower() for p in json.load(sys.stdin)["partitiontable"]["partitions"]))')"
  root_size="$(run_root blockdev --getsize64 "$luks_part")"
  want_root="$(value_of "$("$helper" plan --disk-bytes $((64 * GIB)) --reserved-bytes "$RESERVED")" ROOT_BYTES)"
  if [ "$types" = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b 0fc63daf-8483-4772-8e79-3d69d8477de4 7a2e8d75-3f01-4e5a-b2c9-51f6ed90b8ab 0b6c5d38-8ba9-40aa-a1f6-dcc035f5438d" ] \
     && [ "$root_size" = "$want_root" ] && [ "$store_key" = "$tmp/keys/store.key" ] \
     && run_root cryptsetup isLuks --type luks2 "$store_part"; then
    ok "a 64 GiB disk gets ESP, /boot, a $((root_size / GIB)) GiB LUKS2 root and a LUKS2 store"
  else
    bad "unexpected whole-disk layout: types [$types], root $root_size (planned $want_root), key $store_key"
  fi

  printf '%s' 'correct horse battery staple' > "$tmp/keys/pin"
  if store_stdout="$(run_root "$encryptor" enrol "$luks_part" --key-file "$tmp/keys/luks.key" \
        --passphrase --pin-file "$tmp/keys/pin" \
        --store-part "$store_part" --store-key-file "$store_key" 2>/dev/null)"; then
    recovery="$(printf '%s\n' "$store_stdout" | sed -n 's/^::tilo-recovery-key:://p' | tail -1)"
    printf '%s' "$recovery" > "$tmp/keys/recovery"
    if [ -n "$recovery" ] \
       && run_root cryptsetup open --test-passphrase --key-file "$tmp/keys/recovery" "$store_part" \
       && run_root cryptsetup open --test-passphrase --key-file "$store_key" "$store_part" \
       && ! run_root cryptsetup open --test-passphrase --key-file "$tmp/keys/pin" "$store_part" 2>/dev/null; then
      ok "the install's recovery key and the root's key file open the store; the boot passphrase does not"
    else
      bad "the store does not open with exactly the recovery key and its key file"
    fi
  else
    bad "enrol with a store volume failed (exit $?)"
  fi

  deploy_etc="$tmp/mnt/etc-under-test"
  run_root install -d -m 0755 "$deploy_etc"
  if run_root "$helper" install-config --etc "$deploy_etc" \
       --luks-uuid "$(value_of "$prep" STORE_LUKS_UUID)" --fs-uuid "$(value_of "$prep" STORE_FS_UUID)" \
       --key-file "$store_key" --owner "$me" >/dev/null; then
    # What systemd-cryptsetup and the fstab line do at boot, by hand.
    run_root cryptsetup open --key-file "$deploy_etc/cryptsetup-keys.d/tilo-store.key" "$store_part" tilo-store-under-test
    cleanup_steps+=("run_root cryptsetup close tilo-store-under-test")
    shipped="$(run_root awk '$2=="/var/lib/tilo/store"{print $4}' "$deploy_etc/fstab")"
    case "$shipped" in
      *noatime*context=*) ;;
      *) bad "the installed fstab line carries no usable mount options ('$shipped')" ;;
    esac
    options="$(mount_options "$shipped")"
    mkdir -p "$tmp/store-mnt"
    if run_root mount -t btrfs -o "$options" /dev/mapper/tilo-store-under-test "$tmp/store-mnt"; then
      cleanup_steps+=("run_root umount '$tmp/store-mnt'")
      features="$(run_root btrfs inspect-internal dump-super /dev/mapper/tilo-store-under-test)"
      if grep -q 'BLOCK_GROUP_TREE' <<<"$features" && grep -q 'SIMPLE_QUOTA' <<<"$features" \
         && [ "$(run_root blkid -s LABEL -o value /dev/mapper/tilo-store-under-test)" = tilo-store ]; then
        ok "the store unlocks from the installed key file and mounts with the shipped options"
      else
        bad "the store filesystem lacks its label, block-group tree or simple quotas"
      fi
      run_root umount "$tmp/store-mnt"
    else
      bad "the store does not mount with the shipped options ($options)"
    fi
    run_root cryptsetup close tilo-store-under-test
  else
    bad "install-config failed on the formatted store"
  fi

  if run_root "$encryptor" finish "$luks_part" --key-file "$tmp/keys/luks.key" --mnt "$tmp/mnt" >/dev/null 2>&1 \
     && [ ! -e "$store_key" ] && [ ! -e "$tmp/keys/luks.key" ]; then
    ok "finish removes both install-time key files from the live medium"
  else
    bad "finish left an install-time key file behind"
  fi
else
  bad "prepare failed:"$'\n'"$(cat "$tmp/prepare.err")"
fi

# 2. An existing install: ensure creates, mounts and announces an image store.
truncate -s 64G "$tmp/root.img"
root_loop="$(run_root losetup --find --show "$tmp/root.img")"
cleanup_steps+=("run_root losetup -d '$root_loop'")
run_root mkfs.btrfs -q -f "$root_loop" >/dev/null
r="$tmp/existing"
mkdir -p "$r/fs"
run_root mount "$root_loop" "$r/fs"
cleanup_steps+=("run_root umount -l '$r/fs'")
run_root install -d -m 0755 "$r/fs/etc/tilo" "$r/fs/var-lib-tilo" "$r/fs/store"
printf 'owner=%s\n' "$me" | run_root tee "$r/fs/etc/tilo/store-volume.conf" >/dev/null
# systemctl stand-in: `start <mount>` does what the fstab line does at boot.
cat > "$tmp/systemctl" <<SH
#!/bin/bash
[ "\$1" = start ] || exit 0
export TILO_STORE_IMAGE='$r/fs/var-lib-tilo/store.img'
'$helper' attach >/dev/null || exit 1
line="\$(awk '\$2=="$r/fs/store"' '$r/fs/etc/fstab')"
uuid="\$(printf '%s\n' "\$line" | awk '{print \$1}' | sed 's/^UUID=//')"
opts="\$(printf '%s\n' "\$line" | awk '{print \$4}' | tr ',' '\n' | grep -v $option_filter | paste -sd, -)"
udevadm settle 2>/dev/null || true
dev="\$(losetup -l -n -O NAME -j '$r/fs/var-lib-tilo/store.img' | head -1)"
[ "\$(blkid -s UUID -o value "\$dev")" = "\$uuid" ] || exit 1
mount -t btrfs -o "\$opts" "\$dev" '$r/fs/store'
SH
chmod 0755 "$tmp/systemctl"
cleanup_steps+=("run_root env TILO_STORE_IMAGE='$r/fs/var-lib-tilo/store.img' '$helper' detach")
cleanup_steps+=("run_root umount -l '$r/fs/store'")
if run_root env TILO_STORE_ETC="$r/fs/etc" TILO_STORE_RUNTIME="$r/run" TILO_STORE_MOUNT="$r/fs/store" \
     TILO_STORE_IMAGE="$r/fs/var-lib-tilo/store.img" TILO_STORE_SYSTEMCTL="$tmp/systemctl" \
     "$helper" ensure > "$r/log" 2>&1; then
  ids="$(id -u):$(id -g)"
  image="$r/fs/var-lib-tilo/store.img"
  if [ "$(run_root cat "$r/run/fs.env")" = "TILO_FS_BACKEND_ARGS=\"--backend=auto --store=$r/fs/store --native-owner=$ids\"" ] \
     && findmnt -rn -M "$r/fs/store" -o FSTYPE | grep -qx btrfs \
     && run_root lsattr "$image" | awk '{print $1}' | grep -q C \
     && [ "$(run_root stat -c %a "$image")" = 600 ] \
     && [ "$(run_root stat -c %a "$r/fs/store")" = 700 ] \
     && run_root grep -Fq 'x-systemd.requires=tilo-store-loop.service' "$r/fs/etc/fstab" \
     && run_root grep -Fxq 'kind=image' "$r/fs/etc/tilo/store-volume.conf" \
     && run_root grep -Fxq "owner=$me" "$r/fs/etc/tilo/store-volume.conf"; then
    ok "an install without a store gets a no-CoW image store, mounted and announced for $me"
  else
    bad "the image store was not created, mounted or announced as expected:"$'\n'"$(run_root cat "$r/log")"
  fi
  if [ -e /sys/fs/selinux/enforce ]; then
    if run_root stat -c %C "$r/fs/store" | grep -q ':fusefs_t:'; then
      ok "the store carries the label /var/workspace files had under FUSE"
    else
      bad "the store is labelled $(run_root stat -c %C "$r/fs/store"), not fusefs_t"
    fi
  fi
  # A workspace the daemon created before it knew its owner is handed over.
  run_root btrfs -q subvolume create "$r/fs/store/live/workspace-a" >/dev/null
  run_root touch "$r/fs/store/live/workspace-a/file"
  run_root env TILO_STORE_ETC="$r/fs/etc" TILO_STORE_RUNTIME="$r/run" TILO_STORE_MOUNT="$r/fs/store" \
    TILO_STORE_IMAGE="$image" TILO_STORE_SYSTEMCTL=/bin/false "$helper" ensure > "$r/log2" 2>&1
  if [ "$(run_root stat -c %u:%g "$r/fs/store/live/workspace-a/file")" = "$ids" ] \
     && [ "$(run_root ls "$r/fs/var-lib-tilo")" = store.img ]; then
    ok "the next boot reuses the image and hands root-owned workspaces to the local person"
  else
    bad "a second boot did not reuse the image or left a workspace with root:"$'\n'"$(run_root cat "$r/log2")"
  fi
else
  bad "ensure failed on an install without a store:"$'\n'"$(run_root cat "$r/log")"
fi

[ "$fail" -eq 0 ] || exit 1
echo "store volume: all checks passed"
