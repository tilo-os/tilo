#!/usr/bin/env bash
# The page module and what it runs: `tilolang_web.js`, `tilolang_web_bg.wasm` and
# `tilolang_web.d.ts` (wasm-bindgen's `web` target); `apps.json`, every file of the apps in
# `apps/tl` by its path (a package's `media/` base64) and the manifest and surface of every native app in `apps/` that has
# both (what a package `use`s as metadata), which `open_app` and `compile_package` take as they
# are; and `fonts/`,
# the product catalog's startup fonts a page hands over (`add_font`) before it opens an app and
# the web cuts of Tilo Sans the page's stylesheet names (`/fonts/*.woff2`).
#
#   crates/lang/tilolang-web/build-page.sh [OUT [BUILT_MODULE_DIR]]     (default: target/tilolang-web)
#
# PROFILE picks the cargo profile (default `wasm-release`; `wasm-dev` builds faster).
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/../../.."
out="${1:-target/tilolang-web}"
mkdir -p "$out/fonts" "$out/apps"
if [[ -n ${2:-} ]]; then
  cp -a "$2/." "$out/"
else
  bash crates/lang/tilolang-web/build-module.sh "$out"
fi

python3 - "$out" <<'PY'
import base64, json, pathlib, re, sys
out = pathlib.Path(sys.argv[1])
names = {"app.ids", "tilo-app.toml", "surface.json"}
files = {}
pkg_files = {}
native_files = {}

for path in sorted(pathlib.Path("apps/tl").rglob("*")):
    if not path.is_file():
        continue
    rel = path.relative_to("apps/tl")
    slug = rel.parts[0]
    if "media" in rel.parts[1:-1]:
        val = base64.b64encode(path.read_bytes()).decode("ascii")
    elif path.suffix in {".tl", ".ftl"} or path.name in names:
        val = path.read_text(encoding="utf-8")
    else:
        continue
    posix = path.as_posix()
    files[posix] = val
    pkg_files.setdefault(slug, {})[posix] = val

# A directory with a manifest and a surface is a native app a package can `use`.
for app in sorted(pathlib.Path("apps").glob("*")):
    if (app / "tilo-app.toml").is_file() and (app / "surface.json").is_file():
        for name in ("tilo-app.toml", "surface.json"):
            path = app / name
            val = path.read_text(encoding="utf-8")
            files[path.as_posix()] = val
            native_files[path.as_posix()] = val

(out / "apps.json").write_text(json.dumps(files, ensure_ascii=False), encoding="utf-8")

# Build per-app index and lazy bundles (app + transitive `use` dependencies + native surfaces)
id_to_slug = {}
app_meta = {}
direct_uses = {}
for slug, pmap in sorted(pkg_files.items()):
    app_tl = pmap.get(f"apps/tl/{slug}/app.tl", "")
    has_tl = any(p.endswith(".tl") for p in pmap)
    has_root = any(re.search(r'^\s*root\s+', txt, re.M) for p, txt in pmap.items() if p.endswith(".tl"))
    m = re.search(r'^app\s+([\w.-]+)\s+"([^"]+)"', app_tl, re.M)
    app_id = m.group(1) if m else f"so.tilo.{slug}"
    title = m.group(2) if m else slug
    id_to_slug[app_id] = slug
    if has_tl and has_root:
        app_meta[slug] = {"dir": f"apps/tl/{slug}", "slug": slug, "appId": app_id, "title": title}
    uses = set()
    for p, txt in pmap.items():
        if p.endswith(".tl"):
            for um in re.finditer(r'^\s*use\s+([\w.-]+)', txt, re.M):
                uses.add(um.group(1))
    # The stack pops the last import first. Visit siblings by id so the file map
    # and the startup package that embeds it have stable key order across builds.
    direct_uses[slug] = sorted(uses, reverse=True)

index = [app_meta[s] for s in sorted(app_meta)]
(out / "apps-index.json").write_text(json.dumps(index, ensure_ascii=False), encoding="utf-8")

for slug in sorted(pkg_files):
    bundle = dict(native_files)
    seen = set()
    stack = [slug]
    while stack:
        cur = stack.pop()
        if cur in seen or cur not in pkg_files:
            continue
        seen.add(cur)
        bundle.update(pkg_files[cur])
        for dep_id in direct_uses.get(cur, ()):
            dep_slug = id_to_slug.get(dep_id)
            if dep_slug and dep_slug not in seen:
                stack.append(dep_slug)
    (out / "apps" / f"{slug}.json").write_text(json.dumps(bundle, ensure_ascii=False), encoding="utf-8")
PY

fonts="$(python3 -I tools/font-catalog.py root crates/ui/ui-core/assets/fonts --scope product)"
python3 - "$fonts" "$out/fonts" <<'PY'
import pathlib, shutil, sys, tomllib
manifest = tomllib.loads(pathlib.Path("crates/platform/font-catalog/manifest.toml").read_text())
for font in manifest["font"]:
    if font["scope"] == "product" and font.get("browser_startup"):
        shutil.copyfile(pathlib.Path(sys.argv[1]) / font["file"], pathlib.Path(sys.argv[2]) / font["file"])
PY
# CSS loads these only when a device lacks a suitable local face.
cp "$fonts/NotoSansMono[wght].ttf" "$out/fonts/NotoSansMono.ttf"
cp crates/ui/ui-core/assets/fonts/LICENSES/{Noto-Latin-Greek-Cyrillic-OFL,FONT-COPYRIGHT-NOTICES}.txt "$out/fonts/"
cp "$fonts/NotoSansMath-Regular.ttf" crates/ui/ui-core/assets/fonts/LICENSES/Noto-Sans-Math-OFL.txt "$out/fonts/"
cp "$fonts/Noto-COLRv1.ttf" crates/ui/ui-core/assets/fonts/LICENSES/Noto-Color-Emoji-OFL.txt "$out/fonts/"
web="$(python3 -I tools/font-catalog.py root crates/ui/ui-core/assets/fonts --scope web)"
cp "$web"/*.woff2 "$out/fonts/"
# Ship the same first window locally and on the site. The browser restores
# these modules into its package cache instead of compiling them on first paint.
node crates/core/tilo-browser-runtime/scripts/compile-startup.mjs "$out"
ls -l "$out" "$out/fonts"
