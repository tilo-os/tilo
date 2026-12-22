#!/usr/bin/env bash
# Run what of the Windows imager can run without Windows, under Wine (x86_64
# only: the builder's Wine runs x86 programs).
#
#   wine-test.sh units <imager-tests.exe>     the imager's unit tests
#   wine-test.sh install <package-dir>        install the package silently, check what it
#                                             installed, uninstall
#   wine-test.sh runtime <tilo-runtime.exe>   the platform layer's tests, then the device daemon,
#                                             which must answer a client
#
# Wine is not Windows: the disk, volume and privilege APIs the media writer
# uses are partial or missing there, so tests that need them are listed in
# tools/ci/windows/wine-skip.txt with the reason, and run on real Windows
# Everything else must pass.
set -euo pipefail

# Wine describes a file's access from its Unix mode bits: group and other bits become entries for
# groups and Everyone, and a directory made under one inherits them, whatever protected list the
# program sets. A Windows profile is private to its account, so everything Wine makes here is too.
umask 077

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
mode="${1:?units, install or runtime}"
# On disk, not in TMPDIR: Wine reports a tmpfs drive as a virtual disk, which
# the unit tests' storage refuses as Windows would.
root=""
for candidate in ${TILO_WINE_ROOT:+"$TILO_WINE_ROOT"} /target/wine /var/tmp/tilo-wine "${HOME:-/nonexistent}/.cache/tilo-wine"; do
  mkdir -p "$candidate" 2>/dev/null || continue
  type="$(stat -f -c %t "$candidate")"
  printf 'wine prefix root %s: filesystem 0x%s\n' "$candidate" "$type"
  if [ "$type" != 1021994 ]; then root="$candidate"; break; fi
done
[ -n "$root" ] || { printf 'no disk-backed directory for the Wine prefix (all tmpfs)\n' >&2; exit 1; }
prefix="$(mktemp -d "$root/prefix.XXXXXX")"
trap 'wineserver -k >/dev/null 2>&1 || true; rm -rf -- "$prefix"' EXIT
# winedbg off: a crashing program ends instead of waiting for a debugger.
export WINEPREFIX="$prefix" WINEDEBUG="${WINEDEBUG:--all}" WINEDLLOVERRIDES="mscoree,mshtml=;winedbg.exe=d"
# Wine maps Windows Unicode names through the locale of its Unix host.
export LC_ALL=C.UTF-8
bash "$here/wine-prefix.sh"

case "$mode" in
  units)
    tests="${2:?the imager-tests.exe to run}"
    skips=()
    while IFS=$'\t' read -r name _; do
      case "$name" in ''|'#'*) continue ;; esac
      skips+=(--skip "$name")
    done < "$here/wine-skip.txt"
    # One test at a time and uncaptured, so each failure's message follows its
    # name and a test that hangs or crashes Wine is the last one started; a
    # hard limit so a hang fails instead of holding the node.
    timeout --kill-after=30 "${TILO_WINE_TEST_TIMEOUT:-1800}" \
      wine "$tests" --test-threads 1 --nocapture "${skips[@]}"
    ;;
  install)
    package="${2:?package directory}"
    arch=x86_64
    setup="$package/tilo-imager-setup-windows-$arch.exe"
    (cd "$package" && sha256sum --check --strict "$(basename -- "$setup").sha256")
    install='C:\Tilo Installer'
    dir="$WINEPREFIX/drive_c/Tilo Installer"
    classes='HKCU\Software\Classes'
    review="$classes\SystemFileAssociations\.zst\shell\Tilo.ReviewImage"
    wine reg add "$classes\.zst" /ve /d ExistingExtractor /f
    wine "$setup" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART "/DIR=$install" "/LOG=C:\\setup.log" \
      || { cat "$WINEPREFIX/drive_c/setup.log" >&2; exit 1; }
    wineserver -w
    for file in tilo-imager.exe README.md Start-Tilo-Imager.ps1 unins000.exe; do
      [ -s "$dir/$file" ] || { printf 'the installer did not install %s\n' "$file" >&2; exit 1; }
    done
    cmp "$dir/tilo-imager.exe" "$package/tilo-imager-windows-$arch.exe"
    # Keep both paths quoted, including when the install folder contains spaces.
    wine reg query "$review\command" /ve | grep -F "\"$install\tilo-imager.exe\" \"%1\""
    wine reg query "$review" /v AppliesTo | grep -F 'System.FileName:~>".img.zst"'
    wine reg query "$review" /v MultiSelectModel | grep -F Single
    wine reg query "$classes\.zst" /ve | grep -F ExistingExtractor
    # The start menu entry the installer created.
    find "$WINEPREFIX/drive_c" -path '*Start Menu*' -name 'Tilo Installer.lnk' | grep -q . \
      || { printf 'no start menu shortcut\n' >&2; exit 1; }
    # The installed imager is not started here: its storage (tilo-files)
    # publishes only to volumes with positive local-disk evidence, which
    # Wine's volumes do not give, so rendering its UI is left to Windows.
    wine "$dir/unins000.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
    wineserver -w
    [ ! -e "$dir/tilo-imager.exe" ] || { printf 'uninstalling left the program behind\n' >&2; exit 1; }
    if wine reg query "$review" >/dev/null 2>&1; then
      printf 'uninstalling left the image review command behind\n' >&2
      exit 1
    fi
    wine reg query "$classes\.zst" /ve | grep -F ExistingExtractor
    printf 'installed and uninstalled %s under Wine\n' "$(basename -- "$setup")"
    ;;
  runtime)
    # The daemon is the first thing a Windows user reaches: it must serve, and
    # answer a client on its native endpoint, as it does everywhere else.
    runtime="${2:?the tilo-runtime.exe to run}"
    # The platform layer's own tests first: pipes, account checks and the rest
    # the daemon stands on, less what Wine cannot show (wine-skip.txt).
    skips=()
    while IFS=$'\t' read -r name _; do
      case "$name" in ''|'#'*) continue ;; esac
      skips+=(--skip "$name")
    done < "$here/wine-skip.txt"
    for tests in "$(dirname -- "$runtime")"/platform-tests/*.exe; do
      printf 'running %s under Wine\n' "$(basename -- "$tests")"
      timeout --kill-after=30 "${TILO_WINE_TEST_TIMEOUT:-600}" \
        wine "$tests" --test-threads 1 --nocapture "${skips[@]}"
    done
    profile='C:\tilo-runtime-profile'
    log="$prefix/daemon.log"
    timeout --kill-after=30 600 wine "$runtime" --profile "$profile" >"$log" 2>&1 &
    daemon=$!
    # An MCP client's first request, carried to the daemon by `--connect`: its
    # answer comes from the daemon's native endpoint (a named pipe here).
    ask='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"wine-test","version":"1"}}}'
    answer=""
    # One startup budget, including time a stalled client spends waiting on its pipe.
    deadline=$((SECONDS + 120))
    while (( SECONDS < deadline )); do
      remaining=$((deadline - SECONDS))
      if (( remaining > 60 )); then remaining=60; fi
      (( remaining > 0 )) || break
      kill -0 "$daemon" 2>/dev/null || break
      answer="$(printf '%s\n' "$ask" \
        | timeout --kill-after=5 "$remaining" wine "$runtime" --profile "$profile" --connect 2>"$prefix/client.log" \
        | head -n 1 || true)"
      case "$answer" in *'"result"'*) break ;; esac
      sleep 1
    done
    kill "$daemon" 2>/dev/null || true
    wait "$daemon" 2>/dev/null || true
    case "$answer" in
      *'"result"'*) printf 'the Windows daemon served: %s\n' "$answer" ;;
      *)
        printf 'the Windows daemon answered no client (last answer: %s); its log:\n' "${answer:-none}" >&2
        if [ -s "$prefix/client.log" ]; then cat "$prefix/client.log" >&2; fi
        cat "$log" >&2
        exit 1
        ;;
    esac
    ;;
  *) printf 'unknown mode: %s\n' "$mode" >&2; exit 2 ;;
esac
