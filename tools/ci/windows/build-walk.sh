#!/usr/bin/env bash
# Build the Windows programs and app used only by walk.sh.
# Wine has no AppContainer. Keep the unconfined test daemon out of build.sh
# and every shipping package (tools/policy/check_test_support_shipping.py).
set -euo pipefail
umask 077

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
sdk="${1:?SDK archive}" out="${2:?output directory}"
. "$here/xwin-env.sh"
target="$(windows_target x86_64)"
use_windows_sdk x86_64 "$sdk"
cargo xwin build --locked -p tilo-daemon --features test-support \
  --bin tilo-runtime-unconfined-test --target "$target"
cargo xwin build --locked -p package-actions --bin app --target "$target"
rm -rf -- "$out" && mkdir -p "$out/apps"
for program in tilo-runtime-unconfined-test app; do
  install -m 0644 "${CARGO_TARGET_DIR:-target}/$target/debug/$program.exe" "$out/$program.exe"
done
# The app, built and signed as a person's own app is: by a publisher no one vouches for.
/target/lounge-local/tilo-runtime-bundle key generate --out "$out/apps/.publisher.json"
/target/debug/tilolang build --locked apps/tl/video --search apps/tl --out "$out/apps" \
  --identity "$out/apps/.publisher.json"
rm -f -- "$out/apps/.publisher.json"
[ -f "$out/apps/video.tapp" ] || { printf 'apps/tl/video built no video.tapp\n' >&2; exit 1; }
