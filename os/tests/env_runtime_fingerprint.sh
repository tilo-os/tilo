#!/usr/bin/env bash
# The env-runtime is published as env-runtime:set-<fingerprint>, and the
# fingerprint covers the package format its .tapp is packed in as well as
# os/Containerfile.env-runtime. A new writer changes the package ids to
# which the published tools are bound, even if older packages remain readable.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

layout() { # format
  rm -rf "$work/repo"
  mkdir -p "$work/repo/os/dev" "$work/repo/crates/core/registry-types/src"
  cp "$repo/os/dev/resolve-env-runtime.sh" "$work/repo/os/dev/"
  cp "$repo/os/Containerfile.env-runtime" "$work/repo/os/"
  printf 'pub const PACKAGE_FORMAT_VERSION: u32 = %s;\n' "$1" \
    > "$work/repo/crates/core/registry-types/src/lib.rs"
}
tag() { bash "$work/repo/os/dev/resolve-env-runtime.sh" --tag; }

layout 2; two="$(tag)"
layout 2; [ "$(tag)" = "$two" ] || { echo "the same definition and format resolve another runtime" >&2; exit 1; }
layout 3; three="$(tag)"
[ "$three" != "$two" ] || { echo "a package format change resolves the same runtime" >&2; exit 1; }
[[ $two =~ ^set-[0-9a-f]{64}$ ]] || { echo "unexpected tag $two" >&2; exit 1; }
# The script reads the live constant, so the repository's own format counts.
grep -Eq '^pub const PACKAGE_FORMAT_VERSION: u32 = [0-9]+;$' "$repo/crates/core/registry-types/src/lib.rs"
# Without the constant it refuses rather than resolving a runtime of no known format.
printf '\n' > "$work/repo/crates/core/registry-types/src/lib.rs"
! tag 2>/dev/null
echo 'env-runtime fingerprint covers the package format: ok'

# Exercise the production resolver with a registry and verifier at the process
# boundary. The signed object is the whole index, even on a single-arch host.
mkdir "$work/bin"
export PATH="$work/bin:$PATH" INDEX="$work/index" VERIFIED="$work/verified"
cat > "$work/bin/skopeo" <<'SH'
#!/bin/bash
[[ $1 == inspect && $2 == --raw && $3 == docker://registry.tilo.so/tilo/env-runtime:set-* ]] || exit 2
cat "$INDEX"
SH
cat > "$work/bin/cosign" <<'SH'
#!/bin/bash
[[ $1 == verify && $2 == --key && $3 == */keys/cosign.pub ]] || exit 2
printf '%s\n' "$4" > "$VERIFIED"
exit "${SIGNATURE_STATUS:-0}"
SH
chmod +x "$work/bin/"*
resolve() { bash "$repo/tools/ci/publish/env-runtime.sh" resolve "$work/pin"; }
reject() {
  if resolve > "$work/log" 2>&1 || [ -e "$work/pin/runtime-ref" ]; then
    echo "an unverified or incomplete runtime left a release pin" >&2
    exit 1
  fi
  grep -Fq "$1" "$work/log" || { cat "$work/log" >&2; exit 1; }
}
jq -n '{schemaVersion: 2, manifests: (["amd64","arm64"] | map({
  platform: {os:"linux", architecture:.}, size: 200,
  digest: ("sha256:" + (if . == "amd64" then "a" else "b" end) * 64)
}))}' > "$INDEX"
resolve
pin="registry.tilo.so/tilo/env-runtime@sha256:$(sha256sum < "$INDEX" | cut -d' ' -f1)"
[[ $(cat "$VERIFIED") == "$pin" && $(cat "$work/pin/runtime-ref") == "$pin" ]]
SIGNATURE_STATUS=1 reject 'signature does not verify'
jq 'del(.manifests[1])' "$INDEX" > "$work/one"
mv "$work/one" "$INDEX"
reject 'linux/arm64'
echo 'both release payloads share a verified index: ok'
