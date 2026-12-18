#!/usr/bin/env bash
# Cross-build exact-source Windows ARM64 binaries on Linux ARM64, for hosts without a Rust build
# tree or a Windows build machine:
#
#   cross-arm64.sh tilo-vm OUT  the development CLI, to iterate with WHPX, and its unit tests
#   cross-arm64.sh imager OUT   the imager and its test executable, which runs on the target
#                               host with file-backed firmware variables before any physical write
#
# The builder carries the cross tools. The pinned MSVC CRT and Windows SDK
# come from the release pipeline's private SDK archive.
set -euo pipefail

what=${1:?usage: cross-arm64.sh tilo-vm|imager OUT} out=${2:?usage: cross-arm64.sh tilo-vm|imager OUT}
[[ $(uname -m) == aarch64 ]] || { printf 'cross-arm64.sh runs on ARM64 Linux\n' >&2; exit 1; }
. "$(dirname -- "${BASH_SOURCE[0]}")/xwin-env.sh"
use_windows_sdk aarch64 "${TILO_WINDOWS_SDK:-/target/windows/sdk/sdk-aarch64.tar.zst}"
target=$(realpath -m "${CARGO_TARGET_DIR:-target}")/aarch64-pc-windows-msvc/release
commit=${T_COMMIT:-$(git rev-parse --verify HEAD)}
[[ $commit =~ ^[0-9a-f]{40}$ ]] || { echo "missing or invalid Windows ARM64 source commit" >&2; exit 1; }
rm -rf "$out"
mkdir -p "$out"
printf '%s\n' "$commit" > "$out/source-commit.txt"

case $what in
  tilo-vm)
    cargo xwin build -p tilo-vm --locked --release --target aarch64-pc-windows-msvc
    cargo test -p tilo-vm --locked --lib
    cp "$target/tilo-vm.exe" "$out/tilo-vm.exe"
    (cd "$out" && sha256sum tilo-vm.exe > tilo-vm.exe.sha256)
    ;;
  imager)
    # A file-backed firmware handoff test binary, not the optimized public imager release: skip
    # workspace fat LTO, which links for minutes.
    export CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
    cargo xwin test -p imager --lib --locked --release --features installation --target aarch64-pc-windows-msvc --no-run
    cargo xwin build -p imager --bin imager --locked --release --features installation --target aarch64-pc-windows-msvc
    cp "$target/imager.exe" "$out/imager.exe"
    mapfile -t tests < <(find "$target/deps" -maxdepth 1 -name 'imager-*.exe' | sort)
    [[ ${#tests[@]} == 1 ]] || { printf 'expected one imager test executable, found %s\n' "${#tests[@]}" >&2; exit 1; }
    cp "${tests[0]}" "$out/imager-tests.exe"
    (cd "$out" && sha256sum imager.exe imager-tests.exe source-commit.txt > sha256.txt)
    ;;
  *)
    printf 'usage: cross-arm64.sh tilo-vm|imager OUT\n' >&2
    exit 2
    ;;
esac
printf 'Windows ARM64 %s from %s: t outputs windows-arm64-%s\n' "$what" "$commit" "$what"
