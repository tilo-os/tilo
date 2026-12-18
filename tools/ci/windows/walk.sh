#!/usr/bin/env bash
# A person's use of the Windows daemon, walked under Wine: a tilolang app installed, opened,
# looked at, acted on and read back from History, and a clip played.
set -euo pipefail

# Wine describes a file's access from its Unix mode bits: group and other bits become entries for
# groups and Everyone, and a directory made under one inherits them, whatever protected list the
# program sets. A Windows profile is private to its account, so everything Wine makes here is too.
umask 077

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
walk="${1:?walk build}" runtime="${2:?runtime build}" out="${3:?output directory}"
# Use a fresh profile for each walk. A tmpfs drive is a virtual disk to Wine.
root=/target/wine
mkdir -p "$root" 2>/dev/null || root="${TMPDIR:-/tmp}"
WINEPREFIX=$(mktemp -d "$root/tilo-walk-wine.XXXXXXXX")
export WINEPREFIX
trap 'rm -rf -- "$WINEPREFIX"' EXIT
bash "$here/wine-prefix.sh"
# Assemble the installation here so neither build waits for the other.
installed="$WINEPREFIX/drive_c/tilo"
mkdir -p "$out" "$installed"
cp -a -- "$walk/." "$runtime/runtimes" "$installed/"
# The clip a person drops on Video: VP8 in WebM, which the carried runtime decodes.
clip="$WINEPREFIX/clip.webm"
gst-launch-1.0 -q videotestsrc num-buffers=90 pattern=smpte \
  ! video/x-raw,width=320,height=240,framerate=30/1 ! vp8enc ! webmmux \
  ! filesink location="$clip"
python3 -I "$here/walk.py" --walk "$installed" --clip "$clip" --out "$out"
