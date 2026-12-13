#!/usr/bin/env bash
# The web entry image's build context (crates/core/tilo-browser-runtime/container): the
# web entry's bundle (web-entry-bundle.sh, the web-entry-bundle check's output) laid out under
# its content version, the developer docs (tools/docs/build-site.sh, the docs-site check's output)
# under docs/, and the server's files.
# usage: web-entry-context.sh OUT BUNDLE DOCS
set -euo pipefail
. "$(dirname -- "${BASH_SOURCE[0]}")/lib.sh"
usage='usage: web-entry-context.sh OUT BUNDLE DOCS'
out=${1:?$usage}
bundle=${2:?$usage}
docs=${3:?$usage}
cd "$repo_root"
[[ -f $bundle/build.json ]] || die "no web entry bundle at $bundle"
[[ -f $docs/index.html && -f $docs/llms.txt ]] || die "no developer docs at $docs"
rm -rf "$out"
mkdir -p "$out"
container=crates/core/tilo-browser-runtime/container
python3 -I "$container/layout.py" "$bundle" "$out/site"
cp -a "$docs" "$out/site/docs"
tilolang_web=${4:-${TILO_TILOLANG_WEB_DIR:-${CARGO_TARGET_DIR:-$repo_root/target}/tilolang-web}}
if [[ -d $tilolang_web ]]; then
  cp -a "$tilolang_web" "$out/site/tilolang-web"
fi
cp "$container/Containerfile" "$container/Caddyfile" "$container/entrypoint.sh" "$container/compress.sh" "$out/"
# What `curl -fsSL https://<site> | sh` gets: the tilo command's installer.
cp dist/install/tilo.sh "$out/install.sh"
# The image's revision label (the Containerfile's SOURCE_REVISION).
git rev-parse HEAD > "$out/source-revision"
