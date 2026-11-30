#!/usr/bin/env bash
# What a the app release build must show before its packages may be signed, run from the
# repository root after dist/apps/package-apps.sh built every app of the default collection for
# this machine's architecture into target/thin-app and packaged them into dist/app-release.
# Each measurement waits for its own subject: a tapp over its
# budget must not hide the runtime's numbers, or the reverse, so every one runs and the script
# fails at the end if any did. An app over its budget is not a failed step: that app is not
# published, and the publication is what fails the run and names it.
#
#   tools/apps/release-smoke.sh ARCH [FAILED_OUT_DIR]
set -uo pipefail
arch=${1:?usage: release-smoke.sh ARCH [FAILED_OUT_DIR]}
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
# The publication reads the apps this run leaves behind: `<name><TAB><reason>` rows.
out=${2:-}
if [[ -n $out ]]; then
  mkdir -p "$out"
  : > "$out/failed-apps"
fi
GITHUB_STEP_SUMMARY=${GITHUB_STEP_SUMMARY:-/dev/null}
target=${CARGO_TARGET_DIR:-target}
release=${TILO_APP_RELEASE_OUT:-dist/app-release}

# Shipped tapps within their size budget. An app over its budget, or without one, joins the
# failed list and leaves the other apps to publish.
tapp_size() (
  set -euo pipefail
  # Every selected app failed to build: there is no tapp to size, and the publication still
  # ends red, naming them.
  if [[ -f $release/index.json && $(jq '.apps | length' "$release/index.json") -eq 0 \
        && -s $release/failed-apps ]]; then
    printf 'no app was built this run, so none was sized\n'
    return 0
  fi
  failures=$(mktemp)
  trap 'rm -f -- "$failures"' EXIT
  python3 tools/perf/tapp_size_ratchet.py measure "$release" --arch "$arch" \
    --summary "$GITHUB_STEP_SUMMARY" --per-app-failures "$failures"
  if [[ -s $failures ]]; then
    printf 'over their size budget, not published: %s\n' "$(cut -f1 "$failures" | tr '\n' ' ')" \
      | tee -a "$GITHUB_STEP_SUMMARY"
    [[ -z $out ]] || cat "$failures" >> "$out/failed-apps"
  fi
)

# Shared runtime within its size budget.
runtime_size() (
  set -euo pipefail
  python3 tools/perf/runtime_size_ratchet.py measure $target/thin-app/libruntime_dylib.so --arch "$arch" --summary "$GITHUB_STEP_SUMMARY" --apps-dir $target/thin-app --library-dir "$(rustc --print target-libdir)" $(sed "s|^|--engine $target/thin-app/|" "$target/thin-app/runtime-engines")
)

# Report the runtime's loader cost.
loader_cost() (
  set -euo pipefail
  set -euo pipefail
  app=
  for name in $(python3 tools/perf/runtime_size_ratchet.py apps-without-media); do
    [[ -x $target/thin-app/$name ]] && { app=$target/thin-app/$name; break; }
  done
  [[ -n $app ]] || app=$(find $target/thin-app -maxdepth 1 -type f -executable ! -name '*.so' ! -name '*.d' | sort | head -1)
  [[ -n $app ]] || { echo "no built app to load" >&2; exit 1; }
  # Resolved first: an assignment beside LD_DEBUG would print rustc's own statistics.
  # An app need not accept --help; only reaching main matters, so its status is ignored.
  libdir=$(rustc --print target-libdir)
  export LD_LIBRARY_PATH="$target/thin-app:$libdir"
  stats=$(LD_DEBUG=statistics "$app" --help 2>&1 >/dev/null </dev/null \
    | sed -n 's/^ *[0-9]*: *//p' | grep -E 'time|relocations' || true)
  [[ -n $stats ]] || { echo "the loader printed no statistics for $app" >&2; exit 1; }
  loaded=$(LD_DEBUG=files "$app" --help 2>&1 >/dev/null </dev/null \
    | sed -n 's/^[[:space:]]*[0-9]*:[[:space:]]*file=\([^ ]*\) .*/\1/p' | sort -u | tr '\n' ' ' || true)
  printf '%s --help\n%s\nloaded at exec: %s\n' "$(basename "$app")" "$stats" "$loaded" \
    | tee -a "$GITHUB_STEP_SUMMARY"
  # Up, without a display: a headless drive that waits for a widget
  # that never comes keeps the process alive to read its memory.
  runtime=$(mktemp -d)
  chmod 700 "$runtime"
  XDG_RUNTIME_DIR=$runtime "$app" --headless-drive \
    '{"actions":[{"wait_for_named":{"target":"tilo-loader-report","timeout_ms":4000}}]}' \
    >/dev/null 2>&1 </dev/null &
  pid=$!
  sleep 2
  if [[ -r /proc/$pid/smaps_rollup ]]; then
    dirty=$(awk '/^Private_Dirty:/ { print $2 " kB" }' "/proc/$pid/smaps_rollup")
    media=$(awk '/^[0-9a-f]+-[0-9a-f]+ / { lib = ($6 ~ /lib(gst|glib|gobject|gio)/) }
                 lib && /^Private_Dirty:/ { kb += $2 } END { print kb + 0 " kB" }' "/proc/$pid/smaps")
    printf 'private dirty once up: %s, of it in GLib/GStreamer mappings: %s\n' "$dirty" "$media" \
      | tee -a "$GITHUB_STEP_SUMMARY"
  else
    echo "the app exited before its memory could be read" | tee -a "$GITHUB_STEP_SUMMARY"
  fi
  wait "$pid" || true
  rm -rf "$runtime"
)

# Every app draws its first frame against the runtime.
first_frame() (
  set -euo pipefail
  set -euo pipefail
  libdir=$(rustc --print target-libdir)
  driver=$(find /usr/share/vulkan/icd.d -name 'lvp_icd.*.json' -print -quit 2>/dev/null || true)
  [[ -z $driver ]] || export VK_DRIVER_FILES=$driver WGPU_BACKEND=vulkan WGPU_ADAPTER_NAME=llvmpipe
  export LD_LIBRARY_PATH="$target/thin-app:$libdir" LD_BIND_NOW=1
  runtime=$(mktemp -d)
  chmod 700 "$runtime"
  drawn=0 failed=()
  # The apps this release leaves out are not measured: they are already reported, and a
  # second failure here would hide that reason.
  declare -A excluded=()
  if [[ -s $release/failed-apps ]]; then
    while IFS=$'\t' read -r name _reason; do
      [[ -z $name ]] || excluded[$name]=1
    done < "$release/failed-apps"
  fi
  for manifest in apps/*/tilo-app.toml; do
    # Every app may be a tilolang package, and then the pattern matches no manifest.
    [[ -e $manifest ]] || continue
    name=${manifest#apps/}
    name=${name%/tilo-app.toml}
    [[ -z ${excluded[$name]:-} ]] || continue
    binary=$(sed -n 's/^bin  *= *"bin\/\([^"]*\)".*/\1/p' "$manifest" | head -1)
    [[ -x $target/thin-app/$binary ]] || continue
    grep -Eq '^kind *= *"service"' "$manifest" && continue
    shot="$runtime/$binary.png"
    if XDG_RUNTIME_DIR=$runtime timeout 180 "$target/thin-app/$binary" --shots="$shot" \
         >"$runtime/$binary.log" 2>&1 </dev/null && [[ -s $shot ]]; then
      drawn=$((drawn + 1))
    else
      tail -20 "$runtime/$binary.log" >&2 || true
      failed+=("$binary")
    fi
  done
  printf '%s apps drew their first frame against the runtime\n' "$drawn" | tee -a "$GITHUB_STEP_SUMMARY"
  rm -rf "$runtime"
  (( ${#failed[@]} == 0 )) || { echo "no first frame from: ${failed[*]}" >&2; exit 1; }
)

failed=()
# RELEASE_SMOKE_STEPS narrows the run to some of the steps (the size check on main takes the two
# size budgets); a release runs them all.
for step in ${RELEASE_SMOKE_STEPS:-tapp_size runtime_size loader_cost first_frame}; do
  case $step in
    tapp_size|runtime_size|loader_cost|first_frame) ;;
    *) printf 'unknown release smoke step: %s\n' "$step" >&2; exit 2 ;;
  esac
  printf '==> %s\n' "$step"
  "$step" || failed+=("$step")
done
(( ${#failed[@]} == 0 )) || { printf 'release smoke checks failed: %s\n' "${failed[*]}" >&2; exit 1; }
