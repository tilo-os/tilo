#!/usr/bin/env bash
# Lay the views of the tilolang apps out headlessly at the standard window sizes, on the build
# server, one scenario at a time: the report, the layout of each frame a finding came from
# (dump.txt), the same report as JSON and,
# when a run asks for them, PNG captures (one per window, in its light and dark theme) are its
# outputs. It runs the command as `tilo-layout-check` (tools/layout-check), which stages the Mail
# and Tube apps over the sample data their outside services hold, as the published `tilolang`
# cannot.
#
#   tools/ci/layout-check.sh [WIDTHxHEIGHT]
#   tools/ci/layout-check.sh --merge
#
# The `layout-check/{scenario}` checks run it one scenario each, and `layout-check/report` runs
# it with `--merge` over the reports they wrote: their findings together, and the views no
# scenario showed laid out once, so the allow-list's stale lines and the views no scenario
# reaches are still judged. The merged run is the verdict; a scenario's check says what it found
# and passes, and fails only when it could not lay its scenario out. A check of one scenario reads that scenario's file and no other
# scenario of its app (t.toml sets the inputs from tools/layout-check/scenarios.toml), so an edit
# to a scenario reruns its check alone.
#
# The standard sizes are the frames a run reports and the windows it shoots: 320x568 and 390x844,
# a phone's, and 1280x800, a laptop's. The verdict reads every view at every size from 320x568 to
# 3440x1440, so a size given here reports that one's frames alone, never a second pass over the
# apps.
#
# The pictures cost more than the verdict does: each is a software rasterisation of a whole
# window, nine hundred of them to a size, so they are taken only when a run asks for them
# (`shots=true`) rather than on every head. The verdict, the frames its findings came from and
# the counts are always written.
#
# A scenario's check takes the whole-tree run's inputs, which narrow a run to what is being
# looked at. While iterating, name the one scenario (`t test layout-check/tasks/a-busy-week`): a
# run over every app of `apps/tl` takes the machine, and the log says how many core-hours it
# spent (`used` in `t follow --json`).
#   size    the standard size to report and shoot (default: all three)
#   shots   `true` writes the window at each reported size as each stage leaves it, light and
#           dark, to PNGs in its own directory (default: false: the verdict's frames alone)
#   press   a control's words, pressed before each window is read at the first reported size,
#   press   a control's words, pressed before each window is read at the first reported size,
#           where the shots show it (default: none); a page holding the control below the window
#           is scrolled to it first, as a person scrolls to what they press; name a size beside
#           it to press elsewhere, and join labels with `;` to press one after another
#           (`"Fastmail; Delete item"`), each where the last left the window
#   dump    `true` prints every frame laid out at the reported sizes, not only the frames a
#           finding came from (default: false)
#   shot_height  takes the shots in a window this tall at the size's width, so the lower part
#           of a long page shows (default: the size's own height)
#   hover   `X,Y`: the pointer rests there once the press is made, so the shots show what
#           pointing there shows, a chart's readout (default: nowhere)
#   state   a view state's value before anyone picks, as the app writes it
#           (`picked=studio`), so a screen behind a pick is the one shot (default: the view's own)
#   locale    lays every window out for a person reading in that language (`de-DE`; default
#           `en-US`), the words of the shots too
#
#   t test layout-check/tasks/a-busy-week --input size=390x844 --input shots=true \
#       --input press="Mark Buy oat milk and eggs done" --input dump=true
#
# `t outputs layout-check/tasks/a-busy-week --to DIR` fetches a check's report and dump (and its
# shots, from a run that asked for them). The whole tree's pass is `t test layout-check`, which
# runs every scenario's check and the report over them; never run one scenario's check on a
# workstation, and never the whole tree's pass anywhere but a build server.
set -euo pipefail
repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
cd -- "$repo"

# The whole tree's report from the reports the runs of its scenarios wrote (see below).
merge=false
if [[ ${1:-} == --merge ]]; then
    merge=true
    shift
fi

# The standard sizes, unless one is named: the phones' and the laptop's.
sizes=()
if [[ -n ${1:-} ]]; then
    sizes=("$1")
elif [[ -n ${T_INPUT_SIZE:-} ]]; then
    sizes=("$T_INPUT_SIZE")
else
    sizes=(320x568 390x844 1280x800)
fi

# The build gets the caller's environment and the inputs every job's build shares
# (tools/test-env.sh --build); the layout that follows gets the test environment (the product's
# fonts, lavapipe, a fresh HOME). A variable in a build's environment keys every build script's
# and proc macro's cache entry by it, and the test environment's differ per job, so a build that
# carried one would share no cache with any other job's. TILO_BUILT_FOR_TEST_ENV marks the pass
# the build made. On t the tool is built once for each architecture, by the `layout-check-tool-{arch}`
# checks every scenario's check needs (TILO_LAYOUT_CHECK_BUILT), and no scenario's job compiles it
# again.
if [[ -z ${TILO_BUILT_FOR_TEST_ENV:-} ]]; then
    if [[ -z ${TILO_LAYOUT_CHECK_BUILT:-} ]]; then
        bash "$repo/tools/test-env.sh" --build cargo build --locked -p tilo-layout-check --bin tilo-layout-check
    fi
    TILO_BUILT_FOR_TEST_ENV=1 \
        exec bash "$repo/tools/test-env.sh" bash "$repo/tools/ci/layout-check.sh" "$@"
fi

target=${CARGO_TARGET_DIR:-target}
# The tool is a native binary, so the check that needs it is given one per architecture and runs
# the one this node execs. A run outside t builds its own into the build directory instead.
tool=$target/layout-check-tool/$(uname -m)/tilo-layout-check
[[ -x $tool ]] || tool=$target/debug/tilo-layout-check
base=$target/layout-check
app=${T_INPUT_APP:-}
name=${T_INPUT_NAME:-}
file=${T_INPUT_SCENARIO_FILE:-}
out=$base/${name:-manual}
if $merge; then
    out=$base/report
fi
rm -rf -- "$out"
mkdir -p -- "$out"

press=${T_INPUT_PRESS:-}
dump=${T_INPUT_DUMP:-false}
shots=${T_INPUT_SHOTS:-false}
shot_height=${T_INPUT_SHOT_HEIGHT:-}
hover=${T_INPUT_HOVER:-}
state=${T_INPUT_STATE:-}
scenario=${T_INPUT_SCENARIO:-}
locale=${T_INPUT_LOCALE:-}
theme=${T_INPUT_THEME:-}
text_scale=${T_INPUT_TEXT_SCALE:-}
display_scale=${T_INPUT_DISPLAY_SCALE:-}
targets=${T_INPUT_TARGETS:-false}
restage=${T_INPUT_RESTAGE:-}
motion=${T_INPUT_MOTION:-}
expect_text=${T_INPUT_EXPECT_TEXT:-}
expect_widget=${T_INPUT_EXPECT_WIDGET:-}
expect_length=${T_INPUT_EXPECT_LENGTH:-}
case $dump in true|false) ;; *) echo "dump must be true or false, not $dump" >&2; exit 2 ;; esac
case $shots in true|false) ;; *) echo "shots must be true or false, not $shots" >&2; exit 2 ;; esac

# Every app in `apps/tl`: a package directory with an `app.tl`, as the library's own tests find
# them, so an app added there is laid out without being named here. `app` lays out one instead.
apps=()
if [[ -n $app ]]; then
    [[ -f ${app%/}/app.tl ]] || { echo "app $app: no such package, which is a directory with an app.tl" >&2; exit 2; }
    apps=("$app")
else
    for dir in apps/tl/*/; do
        [[ -f $dir/app.tl ]] && apps+=("$dir")
    done
fi
if [[ ${#apps[@]} -eq 0 ]]; then
    echo "layout-check: apps/tl holds no app" >&2
    exit 1
fi

# The check of one scenario reads that scenario's file and the code it stands on, and opens none
# of the views no scenario reaches: the run merging every scenario's report opens them once.
opens=(--no-opens)
scenes=()
if [[ -n $file ]]; then
    [[ -f $file ]] || { echo "scenario $file: no such file" >&2; exit 2; }
    scenes=(--scenario-file "$file")
fi
[[ -z $scenario ]] || scenes=(--scenario "$scenario")

# Each label is pressed in turn, where the one before left the window: a row opened, then what
# stands on the page it opened.
presses=()
if [[ -n $press ]]; then
    while IFS= read -r label; do
        [[ -z ${label// /} ]] || presses+=(--press "$label")
    done < <(printf '%s\n' "$press" | tr ';' '\n')
fi
tall=()
[[ -z $shot_height ]] || tall=(--shot-height "$shot_height")
pointing=()
[[ -z $hover ]] || pointing=(--hover "$hover")
states=()
[[ -z $state ]] || states=(--state "$state")
reading=()
[[ -z $locale ]] || reading=(--locale "$locale")
themed=()
[[ -z $theme ]] || themed=(--theme "$theme")
scaled=()
[[ -z $text_scale ]] || scaled+=(--text-scale "$text_scale")
[[ -z $display_scale ]] || scaled+=(--display-scale "$display_scale")
outlined=()
case $targets in
    true) outlined=(--targets) ;;
    false | "") ;;
    *) echo "targets must be true or false, not $targets" >&2; exit 2 ;;
esac
restaged=()
[[ -z $restage ]] || restaged=(--restage "$restage")
[[ -z $motion ]] || restaged+=(--motion "$motion")
expected=()
[[ -z $expect_text ]] || expected+=(--expect "text:$expect_text")
[[ -z $expect_widget ]] || expected+=(--expect "widget:$expect_widget")
[[ -z $expect_length ]] || expected+=(--expect "length:$expect_length")

if $merge; then
    # The whole tree as one report: every report the runs of the scenarios wrote under the build
    # directory, their findings together, and the views no scenario showed opened once. A
    # scenario whose run wrote none (it failed to compile, say) is named rather than passed over.
    missing=()
    while IFS= read -r line; do
        entry=${line#name = \"}
        entry=${entry%\"}
        [[ -f $base/$entry/report.json ]] || missing+=("$entry")
    done < <(grep '^name = ' tools/layout-check/scenarios.toml)
    if [[ ${#missing[@]} -gt 0 ]]; then
        echo "layout-check: no report for ${missing[*]}: the runs that check them failed" >&2
        exit 1
    fi
    status=0
    "$tool" "${apps[@]}" \
        --allow tools/layout-check/tests/layout_check/allowed \
        --strict --merge "$base" --report-json "$out/report.json" \
        >"$out/report.txt" 2>"$out/dump.txt" || status=$?
else
    # A narrowing input reads its own layouts: `dump` prints every frame laid out, where the whole
    # tree's run prints the frames its findings came from. Each reported size keeps its own frames
    # and, when the run asks for them, its own shots.
    frames=()
    # Only the interactive preview skips the full layout matrix.
    [[ $name == preview ]] && frames+=(--preview)
    for size in "${sizes[@]}"; do
        if [[ $dump == false ]]; then
            frames+=(--dump-findings "$size")
        else
            frames+=(--dump "$size")
        fi
        if [[ $shots == true ]]; then
            mkdir -p -- "$out/$size"
            frames+=(--shots "$out/$size")
        fi
    done
    # A run of one scenario is not the whole app's verdict: the allow-list's stale lines and the
    # views no scenario reaches are the merged report's to judge. A whole app's run is, when it
    # names no press or pointer.
    verdict=(--strict)
    [[ -n $app || -n $press || -n $hover ]] && verdict=()
    [[ -n $name ]] && { verdict=(); opens=(--no-opens); }
    status=0
    "$tool" "${apps[@]}" \
        --allow tools/layout-check/tests/layout_check/allowed \
        "${verdict[@]}" "${opens[@]}" "${frames[@]}" "${presses[@]}" "${pointing[@]}" "${tall[@]}" \
        "${states[@]}" "${scenes[@]}" "${reading[@]}" "${themed[@]}" "${scaled[@]}" \
        "${outlined[@]}" "${restaged[@]}" "${expected[@]}" --report-json "$out/report.json" \
        >"$out/report.txt" 2>"$out/dump.txt" || status=$?
    # A scenario's findings are data for the run that merges every scenario's report, which is
    # the verdict: this check passes when it laid its scenario out and says what it found. A run
    # that could not lay it out exits 2 and fails here.
    if [[ -n $name && $status -eq 1 ]]; then
        status=0
    fi
fi
cat -- "$out/report.txt"
if [[ ! -s $out/report.txt ]]; then
    echo "layout-check: laying the apps out at ${sizes[*]} wrote no report; it said:" >&2
    tail -n 20 -- "$out/dump.txt" >&2
    exit 1
fi
if [[ $shots == true ]]; then
    for size in "${sizes[@]}"; do
        if ! compgen -G "$out/$size/*.png" >/dev/null; then
            echo "layout-check: no window was shot at $size" >&2
            status=1
        fi
    done
fi
exit "$status"
