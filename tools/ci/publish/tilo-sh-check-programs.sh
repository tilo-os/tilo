#!/usr/bin/env bash
# The local tilo.sh stack's own programs for t's checks of it, built apart from
# the server's context tilo-sh-binaries.sh lays out: the API server, the fake
# Discord, the tilolang process, the mail stand-in and the launcher, in
# `lounge-check` builds. None of them needs the Lounge's programs, fonts or
# apps, so a check of this build starts at once instead of after those, and
# compiles beside them. usage: tilo-sh-check-programs.sh OUT
set -euo pipefail
. "$(dirname -- "${BASH_SOURCE[0]}")/lib.sh"
usage='usage: tilo-sh-check-programs.sh OUT'
out=${1:?$usage}
cd "$repo_root"
target=${CARGO_TARGET_DIR:-$repo_root/target}
cargo build --locked --profile lounge-check -p tilo-api -p fake-discord -p tilolang-process \
  -p tilo-account-probe --example mail_stand_in \
  --bin tilo-api --bin fake-discord --bin tilolang-process
cargo build --locked --profile lounge-check -p launcher --features launcher/dev-overrides \
  --bin tilo-launcher
rm -rf "$out"
mkdir -p "$out"
for bin in tilo-api fake-discord tilolang-process tilo-launcher; do
  cp "$target/lounge-check/$bin" "$out/"
done
cp "$target/lounge-check/examples/mail_stand_in" "$out/mail-stand-in"
