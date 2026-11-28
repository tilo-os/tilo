#!/usr/bin/env bash
# What t's checks of the local tilo.sh stack run natively, built once for both
# of them: the release's code and opt-level without the whole-program link
# (Cargo.toml's `lounge-check`), and the server's laid-out context, which reads
# the apps' history for its surfaces (lounge-context.sh) and carries the product
# font catalog, and the apps its workspace runs. usage: tilo-sh-binaries.sh OUT
# LOUNGE_BINARIES FONTS APPS [PROGRAMS]
#
#   OUT           the stack's own programs in bin/ (TILO_SH_PROGRAMS) and its
#                 lounge/ (TILO_SH_LOUNGE)
#   LOUNGE_BINARIES  lounge-check-binaries' output: tilo-runtime and
#                 discord-worker, built as the Lounge image ships them
#   FONTS         lounge-fonts' output
#   APPS          lounge-check-apps' output: the launcher, the runtime bundles,
#                 the key they and the packages are trusted by, and the packages
#                 the workspace installs
#   PROGRAMS      tilo-sh-check-programs.sh's output, built here when not given
#
# The server is not built again here: its two programs are the ones the Lounge's
# page checks run, and they are the same build the image's context takes.
set -euo pipefail
. "$(dirname -- "${BASH_SOURCE[0]}")/lib.sh"
usage='usage: tilo-sh-binaries.sh OUT LOUNGE_BINARIES FONTS APPS [PROGRAMS]'
out=${1:?$usage}
binaries=${2:?$usage}
fonts=${3:?$usage}
apps=${4:?$usage}
programs=${5:-}
[[ -x $binaries/tilo-runtime && -x $binaries/discord-worker ]] || die "no Lounge programs in $binaries"
[[ -f $fonts/manifest.toml ]] || die "no product font catalog in $fonts"
cd "$repo_root"
rm -rf "$out"
mkdir -p "$out/bin"
# The API server starts a task's tilolang programs in tilolang-process, which it finds beside
# itself: one build, one directory. The VM host's start reads the server's endpoint id from the
# host info the daemon keeps (`web-host.json`).
if [ -n "$programs" ]; then
  for bin in tilo-api fake-discord tilolang-process tilo-launcher mail-stand-in; do
    [[ -x $programs/$bin ]] || die "no $bin among the stack's programs in $programs"
    cp "$programs/$bin" "$out/bin/"
  done
else
  bash tools/ci/publish/tilo-sh-check-programs.sh "$out/bin"
fi
bash tools/ci/publish/lounge-context.sh "$out/lounge" "$binaries" "$fonts" "$apps"
# Outside the image a Tilo program finds the font catalog in fonts/ beside itself,
# and the stack reads this layout as it is (in a check, read-only).
ln -sfn ../fonts "$out/lounge/bin/fonts"
echo "the stack's programs: $out/bin; its server's context: $out/lounge"
