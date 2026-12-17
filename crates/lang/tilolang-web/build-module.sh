#!/usr/bin/env bash
# Compile the browser engine independently of the app sources it will load.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../../.."
profile="${PROFILE:-wasm-release}"
out=${1:?usage: build-module.sh OUT}

cargo build --locked --target wasm32-unknown-unknown --profile "$profile" -p tilolang-web
mkdir -p "$out"
wasm-bindgen --target web --out-dir "$out" \
  "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/$profile/tilolang_web.wasm"

if command -v node >/dev/null 2>&1; then
  node --check "$out/tilolang_web.js"
fi

if [[ ("$profile" == "wasm-release" || "${WASM_OPT:-0}" == "1") ]] && command -v wasm-opt >/dev/null 2>&1; then
  wasm-opt -Oz \
    --enable-bulk-memory \
    --enable-nontrapping-float-to-int \
    --enable-sign-ext \
    --enable-mutable-globals \
    --enable-reference-types \
    --enable-simd \
    "$out/tilolang_web_bg.wasm" -o "$out/tilolang_web_bg.wasm.opt" \
    && mv "$out/tilolang_web_bg.wasm.opt" "$out/tilolang_web_bg.wasm"
fi
