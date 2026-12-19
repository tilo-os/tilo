#!/bin/bash
# Offline dev account credentials reach the target literally, outside the command line.
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin"
export TILO_TEST_REAL_PYTHON="$(command -v python3)"
export TILO_TEST_USER_DIR="$work/user"
mkdir "$TILO_TEST_USER_DIR"

digest="sha256:$(printf 'a%.0s' {1..64})"
cat >"$work/bin/skopeo" <<EOF
#!/bin/sh
printf '%s %s\n' '127.0.0.1:5000/tilo' '$digest'
EOF
cat >"$work/bin/sudo" <<'EOF'
#!/bin/sh
[ "${1:-}" != -n ] || shift
exec "$@"
EOF
for tool in systemd-repart udevadm umount; do
  printf '#!/bin/sh\nexit 0\n' >"$work/bin/$tool"
done
cat >"$work/bin/losetup" <<'EOF'
#!/bin/sh
case " $* " in *' -fP '*) printf '/dev/loop-test\n';; esac
EOF
cp "$repo/os/tests/fixtures/disk-image-python-stub.sh" "$work/bin/python3"
cat >"$work/bin/mount" <<'EOF'
#!/bin/sh
[ "${1:-}" != -o ] || shift 2
case "${1:-}" in
  /dev/loop-testp2)
    mkdir -p "$2/state/deploy/test/etc" "$2/state/os/test/var"
    ;;
esac
exit 0
EOF
# This test checks the credential boundary. os-disk-user runs the script
# with real shadow-utils and SELinux tools inside a disposable VM.
cat >"$work/bin/podman" <<'EOF'
#!/bin/bash
printf '%s\n' "$@" >> "$TILO_TEST_USER_DIR/podman-args"
while (( $# )) && [[ $1 != bash ]]; do shift; done
if [[ ${4:-} == tilo-disk-user ]]; then
  [[ $5 == tester && $6 == wheel ]] || exit 1
  bash -n -c "$3" || exit 1
  cat > "$TILO_TEST_USER_DIR/input"
fi
EOF
printf '#!/bin/sh\nexit 0\n' >"$work/bin/btrfs"
chmod +x "$work/bin/"*

password="test'\$literal"
PATH="$work/bin:$PATH" TILO_DISTROBOX= \
  "$repo/os/dev/disk-image.sh" "code.example/tilo@$digest" "$work/output" \
  --composefs --sealed-source-imgref "127.0.0.1:5000/tilo@$digest" \
  --user "tester:$password:wheel" --size 20G --raw >/dev/null

cd "$TILO_TEST_USER_DIR"
[[ $(<input) == "tester:$password" ]]
if grep -Fq "$password" podman-args; then
  echo "password exposed to the container command line" >&2
  exit 1
fi
printf 'ok: offline account creation passes a literal password on stdin\n'
