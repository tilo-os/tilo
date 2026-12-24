#!/usr/bin/env bash
# tilo-update-channel: which channels an image can follow, the signed reference each names on
# this device, and a developer's pinned build lasting until the channel moves on; and
# tilo-update-policy-set keeping the channel and the pin beside the schedule.
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
channel="$repo/os/usr/libexec/tilo-update-channel"
policy_set="$repo/os/usr/libexec/tilo-update-policy-set"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin" "$work/root/usr/lib/tilo"

# The update policy, written as tilo-update-policy-set writes it (its own paths are fixed).
cat >"$work/bin/policy-set" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$*" >>"$TILO_TEST_CALLS"
case $1 in
  pin) printf 'schedule=system\nmetered=avoid\nchannel=dev\npin=%s\npin-base=%s\n' "$2" "$3" >"$TILO_UPDATE_POLICY" ;;
  unpin) printf 'schedule=system\nmetered=avoid\nchannel=dev\n' >"$TILO_UPDATE_POLICY" ;;
esac
EOF
# The registry: each reference names the digest its file holds.
cat >"$work/bin/skopeo" <<'EOF'
#!/usr/bin/env bash
[[ $1 == inspect && $2 == --raw ]] || exit 2
file="$TILO_TEST_REGISTRY/$(printf '%s' "${3#docker://}" | tr '/:' '__')"
[[ -f $file ]] && cat "$file"
EOF
chmod +x "$work/bin/"*
mkdir -p "$work/registry"

# bootc reports the deployments; the field helper reads one selector from it,
# as the real tilo-image-trust does. A test sets TILO_TEST_BOOTED_TRANSPORT.
cat >"$work/bin/bootc" <<'EOF'
#!/usr/bin/env bash
[[ $1 == status && $2 == --format && $3 == json ]] || exit 2
printf '{"status":{"booted":{"image":{"image":{"image":"%s","transport":"%s"}}}}}\n' \
  "${TILO_TEST_BOOTED_IMAGE:-registry.tilo.so/tilo/tilo-vm:booted}" \
  "${TILO_TEST_BOOTED_TRANSPORT:-registry}"
EOF
cat >"$work/bin/field" <<'EOF'
#!/usr/bin/env bash
[[ $1 == bootc-status-field ]] || exit 2
status="$(cat)"
case "$2" in
  booted-transport) sed -n 's/.*"transport":"\([^"]*\)".*/\1/p' <<<"$status" ;;
  *) exit 3 ;;
esac
EOF
chmod +x "$work/bin/"*

run() {
  PATH="$work/bin:$PATH" TILO_UPDATE_CHANNEL_ROOT="$work/root" TILO_UPDATE_POLICY="$work/policy" \
    TILO_UPDATE_POLICY_SET="$work/bin/policy-set" TILO_UPDATE_CHANNEL_ARCH=x86_64 \
    TILO_UPDATE_CHANNEL_BOOTC="$work/bin/bootc" TILO_UPDATE_CHANNEL_FIELD="$work/bin/field" \
    TILO_TEST_CALLS="$work/calls" TILO_TEST_REGISTRY="$work/registry" \
    bash "$channel" "$@"
}
publish() {  # $1 = reference, $2 = its manifest
  printf '%s' "$2" >"$work/registry/$(printf '%s' "$1" | tr '/:' '__')"
}
expect() {  # $1 = expected output, $2... = command
  local want=$1 got
  shift
  got="$(run "$@")"
  [ "$got" = "$want" ] || { printf 'tilo-update-channel %s: %s, expected %s\n' "$*" "$got" "$want" >&2; exit 1; }
}

# An image that does not say what it is for and how it was built follows nothing.
if run list 2>/dev/null; then
  echo 'an image with no role or build named a channel' >&2
  exit 1
fi
echo desktop >"$work/root/usr/lib/tilo/image-role"
if run list 2>/dev/null; then
  echo 'an image with no build named a channel' >&2
  exit 1
fi

# A release image follows stable only, from the origin it was installed with.
echo release >"$work/root/usr/lib/tilo/image-build"
expect stable list
expect stable current
expect '' ref
if run pin registry.tilo.so/tilo/tilo-vm:main-1a2b3c4-ci-x86_64 2>/dev/null; then
  echo 'a release image took a pinned dev build' >&2
  exit 1
fi
expect registry installed

# A server follows stable from the origin it was installed with, never the desktop's series.
echo server >"$work/root/usr/lib/tilo/image-role"
expect stable list
expect stable current
expect '' ref
if run ref dev 2>/dev/null; then
  echo 'a release server named a dev channel' >&2
  exit 1
fi
printf 'schedule=system\nchannel=dev\n' >"$work/policy"
expect stable current
expect '' next
rm "$work/policy"

# A development server (the server image with the device's steps, a server role and a dev build)
# follows main's development server image by default, and the server's releases on stable; never
# the desktop's dev image or release series.
echo dev >"$work/root/usr/lib/tilo/image-build"
expect $'dev\nstable' list
expect dev current
expect registry.tilo.so/tilo/tilo-vm:server-x86_64-ci ref
expect registry.tilo.so/tilo/tilo-host:latest ref stable
expect registry.tilo.so/tilo/tilo-vm:server-x86_64-ci next
printf 'schedule=system\nchannel=stable\n' >"$work/policy"
expect stable current
expect registry.tilo.so/tilo/tilo-host:latest next
rm "$work/policy"

# A dev image follows dev by default, main's dev image of its architecture or board.
echo desktop >"$work/root/usr/lib/tilo/image-role"
expect $'dev\nstable' list
expect dev current
expect registry.tilo.so/tilo/tilo-vm:x86_64-ci ref
expect registry.tilo.so/tilo/tilo:latest ref stable
printf '{\n  "schema_version": 1,\n  "id": "orangepi-3b-v2-1",\n  "architecture": "aarch64"\n}\n' \
  >"$work/root/usr/lib/tilo/hardware-profile.json"
expect registry.tilo.so/tilo/tilo-vm:orangepi-3b-v2-1-ci ref
expect code.tilo.so/tilo/tilo:orangepi-3b-v2-1-latest ref stable
for model in lenovo-21n1-lcd lenovo-21n1-oled dell-xps13-9345 lenovo-83ed; do
  printf '{\n  "id": "%s"\n}\n' "$model" >"$work/root/usr/lib/tilo/hardware-profile.json"
  host=registry.tilo.so
  if [ "$model" = lenovo-83ed ]; then host=code.tilo.so; fi
  expect "$host/tilo/tilo:$model-latest" ref stable
  expect "registry.tilo.so/tilo/tilo-vm:$model-ci" ref dev
done
rm "$work/root/usr/lib/tilo/hardware-profile.json"
printf 'schedule=daily\nchannel=stable\n' >"$work/policy"
expect stable current
expect registry.tilo.so/tilo/tilo:latest next
printf 'schedule=daily\nchannel=nightly\n' >"$work/policy"
expect dev current

# A pinned build is followed until the channel publishes something new, then dropped.
rm "$work/policy"
publish registry.tilo.so/tilo/tilo-vm:x86_64-ci one
run pin registry.tilo.so/tilo/tilo-vm:main-1a2b3c4-ci-x86_64
grep -Fqx "pin registry.tilo.so/tilo/tilo-vm:main-1a2b3c4-ci-x86_64 sha256:$(printf one | sha256sum | cut -d' ' -f1)" "$work/calls"
expect registry.tilo.so/tilo/tilo-vm:main-1a2b3c4-ci-x86_64 next
rm "$work/registry/"*
expect registry.tilo.so/tilo/tilo-vm:main-1a2b3c4-ci-x86_64 next
publish registry.tilo.so/tilo/tilo-vm:x86_64-ci two
expect registry.tilo.so/tilo/tilo-vm:x86_64-ci next
grep -Fqx unpin "$work/calls"
run pin registry.tilo.so/tilo/tilo-vm-ref:ref-fix-1a2b3c4-x86_64
expect registry.tilo.so/tilo/tilo-vm-ref:ref-fix-1a2b3c4-x86_64 next
for bad in docker.io/library/fedora:latest registry.tilo.so/tilo/tilo-vm-reff:x registry.tilo.so/tilo/tilo:latest 'registry.tilo.so/tilo/tilo-vm:a b'; do
  if run pin "$bad" 2>/dev/null; then
    echo "a pin took $bad" >&2
    exit 1
  fi
done

# A deployment installed from a local medium (oci-archive, docker-archive, oci,
# dir, containers-storage) is a developer's own image, verified where it was
# made. No channel reference replaces it: `next` names nothing, so the update
# path neither switches it nor fetches a registry reference its own policy may
# refuse. It says what it installed from so a caller can tell.
rm -f "$work/policy"
for installed in oci-archive docker-archive oci dir containers-storage; do
  got="$(TILO_TEST_BOOTED_TRANSPORT=$installed run installed)"
  [ "$got" = "$installed" ] || { echo "installed on a $installed deployment: $got, expected $installed" >&2; exit 1; }
  got="$(TILO_TEST_BOOTED_TRANSPORT=$installed run next)"
  [ -z "$got" ] || { echo "a $installed-installed image followed a channel: $got" >&2; exit 1; }
  # Not even a pinned build: only the person installing another image moves it.
  printf 'pin=registry.tilo.so/tilo/tilo-vm:main-1a2b3c4-ci-x86_64\npin-base=sha256:%s\n' \
    "$(printf one | sha256sum | cut -d' ' -f1)" >"$work/policy"
  got="$(TILO_TEST_BOOTED_TRANSPORT=$installed run next)"
  [ "$got" = registry.tilo.so/tilo/tilo-vm:main-1a2b3c4-ci-x86_64 ] || {
    echo "a $installed-installed image lost its pinned build: $got" >&2; exit 1; }
  rm -f "$work/policy"
done
# A registry deployment is unchanged: it follows its channel.
expect registry installed
publish registry.tilo.so/tilo/tilo-vm:x86_64-ci three
expect registry.tilo.so/tilo/tilo-vm:x86_64-ci next
# An image that cannot read its deployment (no bootc, no parser, no booted
# deployment) keeps the previous behaviour: registry, so its channel applies.
for unreadable in absent unparseable; do
  case "$unreadable" in
    absent)  bootc="$work/bin/absent"; field="$work/bin/absent" ;;
    unparseable) bootc="$work/bin/bootc"; field="$work/bin/fails" ;;
  esac
  cat >"$work/bin/fails" <<'EOF'
#!/usr/bin/env bash
exit 3
EOF
  chmod +x "$work/bin/fails"
  got="$(PATH="$work/bin:$PATH" TILO_UPDATE_CHANNEL_ROOT="$work/root" TILO_UPDATE_POLICY="$work/policy" \
    TILO_UPDATE_CHANNEL_BOOTC="$bootc" TILO_UPDATE_CHANNEL_FIELD="$field" \
    bash "$channel" installed)"
  [ "$got" = registry ] || { echo "an unreadable deployment ($unreadable) read as $got, not registry" >&2; exit 1; }
done

# The policy service keeps the channel and the pin beside the schedule, takes only channels the
# image lists, and ends a pin when the channel is chosen.
grep -Fq 'channel-dev|channel-stable)' "$policy_set"
grep -Fq "/usr/libexec/tilo-update-channel list | grep -qx \"\${1#channel-}\"" "$policy_set"
grep -Fq 'channel=${1#channel-} pin= pin_base= ;;' "$policy_set"
grep -Fq "[ -z \"\$pin\" ] || printf 'pin=%s\\npin-base=%s\\n'" "$policy_set"
for unit in tilo-update-policy@channel-dev.service tilo-update-policy@channel-stable.service; do
  grep -Fq "\"$unit\": true" "$repo/os/etc/polkit-1/rules.d/49-tilo-updates.rules"
done
echo 'ok: devices follow their channel or a pinned build until the channel moves on'
