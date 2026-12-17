#!/usr/bin/env bash
# The web entry image's build context (crates/core/tilo-browser-runtime/container): the
# web entry's bundle (web-entry-bundle.sh, the web-entry-bundle check's output) laid out under
# its content version, the developer docs (tools/docs/build-site.sh, the docs-site check's output)
# under docs/, and the server's files.
# usage: web-entry-context.sh OUT BUNDLE DOCS TILOLANG_WEB
set -euo pipefail
. "$(dirname -- "${BASH_SOURCE[0]}")/lib.sh"
usage='usage: web-entry-context.sh OUT BUNDLE DOCS TILOLANG_WEB'
out=${1:?$usage}
bundle=${2:?$usage}
docs=${3:?$usage}
tilolang_web=${4:?$usage}
for file in tilolang_web.js tilolang_web_bg.wasm apps-index.json apps/shell.json apps/assistant.json; do
  [[ -s $tilolang_web/$file ]] || die "missing $file in $tilolang_web"
done
cd "$repo_root"
[[ -f $bundle/build.json ]] || die "no web entry bundle at $bundle"
[[ -f $docs/index.html && -f $docs/llms.txt ]] || die "no developer docs at $docs"
rm -rf "$out"
mkdir -p "$out"
container=crates/core/tilo-browser-runtime/container
python3 -I "$container/layout.py" "$bundle" "$out/site"
cp -a "$docs" "$out/site/docs"
cp -a "$tilolang_web" "$out/site/tilolang-web"
cp "$container/Containerfile" "$container/Caddyfile" "$container/entrypoint.sh" "$container/compress.sh" "$out/"
# What `curl -fsSL https://<site> | sh` gets: the tilo command's installer.
cp dist/install/tilo.sh "$out/install.sh"
# The image's revision label (the Containerfile's SOURCE_REVISION).
git rev-parse HEAD > "$out/source-revision"
