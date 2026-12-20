#!/usr/bin/env bash
# Run only in t's disposable native test VM. Keep all downloaded RPMs in
# the throwaway container and export no layers, package files or caches.
set -euo pipefail
arch=${1:?missing architecture}
[[ $arch == "$(uname -m)" ]]
case ${T_INPUT_SOURCE:?missing source} in
  candidate|feed) ;;
  *) echo "source must be candidate or feed" >&2; exit 1 ;;
esac
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
manifest=$work/media-codecs.json
printf %s "${T_INPUT_MANIFEST_GZIP_BASE64:?missing signed candidate}" | base64 -d | gzip -dc > "$manifest"
printf %s "${T_INPUT_SIGNATURE:?missing signature}" > "$manifest.sig"
"/target/codec-consumer/$arch/tilo-crypto" verify-p256-sha256 keys/extensions.pub "$manifest" "$manifest.sig"
python3 tools/extensions/resolve.py check "$manifest"
image=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["base"]["image"])' "$manifest")
[[ $image =~ ^registry\.tilo\.so/tilo/tilo(-ci|-vm)?@sha256:[0-9a-f]{64}$ ]]
echo "Testing $image"
podman pull -q "$image" >/dev/null
podman run --rm -i --env T_INPUT_SOURCE --network host --security-opt label=disable --cap-add SYS_ADMIN \
  -v "$work:/candidate:ro" -v "/target/codec-consumer/$arch:/consumer:ro" \
  -v "$PWD/os/tests:/checks:ro" --entrypoint /bin/bash "$image" -eu <<'CONTAINER'
status=/var/lib/tilo/extensions/media-codecs.json
trap 'if test -f "$status"; then cat "$status"; fi' EXIT
if gst-inspect-1.0 openh264enc >/dev/null 2>&1; then
  echo "The base image already has the encoder" >&2
  exit 1
fi
if [[ $T_INPUT_SOURCE == feed ]]; then
  /usr/libexec/tilo-extension install:media-codecs
else
  /consumer/qualify
fi
# Deferred installs and feed changes must not qualify a different build.
python3 - <<'PYTHON'
import json
from pathlib import Path
expected = Path("/candidate/media-codecs.json")
base = json.loads(expected.read_bytes())["base"]["packages_sha256"]
saved = Path("/var/lib/tilo/extensions/media-codecs/bases") / base
for suffix in ("", ".sig"):
    if (saved / ("manifest.json" + suffix)).read_bytes() != Path(str(expected) + suffix).read_bytes():
        raise SystemExit("the installed manifest or signature differs from the supplied pair")
PYTHON
# Recheck the saved manifest with the helper shipped in this OS image.
/usr/libexec/tilo-extension activate
cat "$status"
# Match booted systemd mount propagation. Keep the peer group private to
# this container while allowing sysext's worker to publish the /usr mount.
mount --make-private /
mount --make-shared /
mount --bind /run /run
systemd-sysext --no-reload merge
python3 /checks/h264-boot-check.py
bash /checks/airplay-encrypted-session.sh
systemd-sysext --no-reload unmerge
/usr/libexec/tilo-extension remove:media-codecs
test ! -e /var/lib/extensions/tilo-codecs
test ! -e /var/lib/tilo/extensions/media-codecs/enabled
if gst-inspect-1.0 openh264enc >/dev/null 2>&1; then
  echo "The encoder is still available after removal" >&2
  exit 1
fi
CONTAINER
