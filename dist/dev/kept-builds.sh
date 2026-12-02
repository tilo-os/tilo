#!/usr/bin/env bash
# Main's kept builds, for a checkout that asks t for a check's outputs.
#
# Main builds the checks a session, a stack or a walk starts from on an interval (`t.toml`,
# `on = ["idle:..."]`), so a checkout whose sources are a head main built takes them as they are.
# Main moves faster than an interval build: its newest head is usually past the newest head main
# built these at, and building there compiles everything above the crates main moved since. These
# commands find, for a check, the newest commit of main it passed at whose copies of the check's
# inputs this tree's are, and that run's artifacts. A piece built from other sources is another
# program (a kept tilolang compiler that predates the tree's std refused it, 2026-12-03), so a
# tree that changed them builds its own. The search is over every commit the check passed at, not
# only the newest: a tree branched from an older head of main whose compiler crates main has since
# moved is that older head's, and a kept build there is seconds against a full compile here.
#
#   dist/dev/kept-builds.sh head CHECK       the newest commit of main CHECK passed at
#   dist/dev/kept-builds.sh kept CHECK       the newest commit CHECK passed at whose inputs are
#                                            this tree's, and the run t answers for it there, one
#                                            line: `<commit> <run>`
#   dist/dev/kept-builds.sh fetch CHECK DIR  the kept run's artifacts of CHECK into DIR, as `t
#                                            outputs --run` lists them
#
# `--index` judges what a commit stages instead of the working tree (the .tl formatter's hook
# reads the index). TILO_KEPT_TREE judges another tree than this checkout's. TILO_KEPT_WAIT is
# how long a fetch may take; `0` takes no kept build at all.
#
# Nothing here starts a build: `t test --rev` asks at a commit whose verdict the cache holds, so
# the run it starts is answered at once, and `t outputs --run` reads that run's artifacts. A check
# with no passed head among `COVERAGE` commits of main, inputs that differ, a checkout with no t,
# and a run whose artifacts the server dropped exit 1: the caller builds what it otherwise would.
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)
# The tree whose inputs a kept build is checked against: this checkout's, unless a caller names
# another (a test's).
tree=${TILO_KEPT_TREE:-$repo_root}
COVERAGE=${TILO_KEPT_COVERAGE:-200}
# How long a fetch through `t outputs --run` may take before the caller builds instead: a kept
# run's artifacts come in seconds, and a run that is building is a head whose answer went. `0`
# takes no kept build: a caller that wants this tree's own build outright.
WAIT=${TILO_KEPT_WAIT:-180}
cache_dir=${XDG_CACHE_HOME:-$HOME/.cache}/tilo/kept-builds

die() { printf 'kept-builds: %s\n' "$*" >&2; exit 1; }

# The repo as the server names it: the last path of the origin's URL without its `.git`.
repo_name() {
    local name
    name=$(cd "$repo_root" && basename "$(git remote get-url origin 2>/dev/null)" .git 2>/dev/null) || true
    [[ -n ${name:-} ]] || name=tilo
    printf '%s\n' "$name"
}

# The paths `check`'s build reads of the tree, a line each: what a kept build is taken for only
# when this tree's copies are its commit's. A compiler's kind is decided by its own crates (the
# tilolang compiler and its std, not the toolkit it happens to be built beside); a program's by
# every crate it links. A check whose inputs this does not know takes no kept build.
#
# A compiler's tests, benches and examples are no part of it: `cargo build --bin` compiles none of
# them, and a package's lib does not read them. A tree whose crates/lang differs only there is the
# kept run's compiler, and comparing them rebuilt it for a test-only edit: commits that add a test
# under `crates/lang/` beside an app's change each cost a full compile of the binary.
check_inputs() {
    case $1 in
        session-cli | session-tilolang | app-open-tilolang)
            printf '%s\n' crates/lang Cargo.toml Cargo.lock .cargo vendor \
                ':(exclude)crates/lang/*/tests/**' \
                ':(exclude)crates/lang/*/benches/**' \
                ':(exclude)crates/lang/*/examples/**' ;;
        chromium-engine)
            printf '%s\n' scripts/browser crates/engines/chromium-host crates/engines/chromium-blocker ;;
        nested-session-fonts)
            printf '%s\n' crates/ui/ui-core/assets/fonts tools/font-catalog.py ;;
        env-runtime-*)
            printf '%s\n' os tools/ci/publish ;;
        session-* | tilolang-runtime | tilo-sh-programs)
            printf '%s\n' crates Cargo.toml Cargo.lock .cargo vendor ;;
        *) return 1 ;;
    esac
}

# Whether this tree's copies of `check`'s inputs are `commit`'s. With `index`, what the commit
# stages, as the .tl hook reads it (TILO_KEPT_INDEX names the index where the caller's differs
# from git's default); else the working tree, and a file it has not added is a difference too.
inputs_match() {
    local commit=$1 check=$2 index=$3 paths=() ios=()
    mapfile -t paths < <(check_inputs "$check") || return 1
    ((${#paths[@]})) || return 1
    paths+=(':!*.md')
    if [[ -n $index ]]; then
        [[ -n ${TILO_KEPT_INDEX:-} ]] && ios=(env GIT_INDEX_FILE="$TILO_KEPT_INDEX")
        "${ios[@]}" git -C "$tree" diff --cached --quiet "$commit" -- "${paths[@]}" || return 1
    else
        git -C "$tree" diff --quiet "$commit" -- "${paths[@]}" || return 1
        [[ -z $(git -C "$tree" ls-files --others --exclude-standard -- "${paths[@]:0:${#paths[@]}-1}" 2>/dev/null) ]] || return 1
    fi
}

# `t main --coverage` for this repo, kept for a minute: the callers ask it for several checks in
# one run, and it is the same answer for all of them. Its path on stdout.
coverage_json() {
    local file now
    file=$cache_dir/coverage-$(repo_name).json
    mkdir -p "$cache_dir"
    now=$(date +%s)
    if [[ -s $file && $((now - $(stat -c %Y "$file" 2>/dev/null || printf 0))) -lt 60 ]]; then
        printf '%s\n' "$file"
        return 0
    fi
    t main --repo "$(repo_name)" --coverage=$COVERAGE --json > "$file.$$" 2>/dev/null \
        || { rm -f "$file.$$"; return 1; }
    mv -f "$file.$$" "$file"
    printf '%s\n' "$file"
}

# Every commit of main, newest first, `check` has a passing verdict at, from that coverage;
# nothing where the last `COVERAGE` commits have none for it.
passing() {
    local check=$1 file
    file=$(coverage_json) || return 1
    python3 - "$file" "$check" <<'PY'
import json, sys
try:
    commits = json.load(open(sys.argv[1])).get("commits", [])
except Exception:
    raise SystemExit(1)
found = False
for commit in commits:
    if commit.get("checks", {}).get(sys.argv[2]) is True:
        print(commit["sha"])
        found = True
raise SystemExit(0 if found else 1)
PY
}

# The newest commit of main `check` has a passing verdict at, from that coverage; nothing where
# the last `COVERAGE` commits have none for it.
head() {
    local commit
    while IFS= read -r commit; do
        printf '%s\n' "$commit"
        return 0
    done < <(passing "$1")
    return 1
}

# A run of `check` at a commit whose answer is t's kept one: `t test --rev` asks at that commit
# and the cache answers, so the run it starts names the artifacts `t outputs --run` reads. The
# newest commit of main it passed at whose inputs are this tree's: older heads are passed over
# until one is, since a tree branched from an older head is that head's compiler.
kept() {
    local check=$1 index=$2 commit run
    ((WAIT != 0)) || return 1
    # The commit must be here for `t test --rev` to name it. A copy of the tree with no git (a t
    # job's) has no history to read, and takes nothing: it cannot say the inputs are the commit's.
    git -C "$tree" rev-parse --is-inside-work-tree >/dev/null 2>&1 || return 1
    while IFS= read -r commit; do
        git -C "$tree" cat-file -e "$commit^{commit}" 2>/dev/null || continue
        inputs_match "$commit" "$check" "$index" || continue
        run=$(cd "$repo_root" && t test --rev "$commit" "$check" --detach --json 2>/dev/null \
            | python3 -c 'import json, sys
try: print(json.load(sys.stdin).get("run", ""))
except Exception: print("")' 2>/dev/null) || continue
        [[ -n $run ]] || continue
        printf '%s %s\n' "$commit" "$run"
        return 0
    done < <(passing "$check")
    return 1
}

# The kept run's artifacts of `check` into `dir`, as `t outputs` writes them and lists them.
fetch() {
    local check=$1 dir=$2 index=$3 line commit run bound=()
    line=$(kept "$check" "$index") || return 1
    read -r commit run <<< "$line"
    [[ -n $commit && -n $run ]] || return 1
    mkdir -p "$dir"
    printf 'kept-builds: %s from main %s (%s)\n' "$check" "$commit" "$run" >&2
    command -v timeout >/dev/null && bound=(timeout "$WAIT")
    (cd "$repo_root" && "${bound[@]}" t outputs --human --run "$run" "$check" --to "$dir")
}

index=
case ${1:-} in
    head) shift; (($# == 1)) || die "head takes a check"; head "$1" ;;
    kept | fetch)
        command=$1
        shift
        [[ ${1:-} == --index ]] && { index=1; shift; }
        if [[ $command == kept ]]; then
            (($# == 1)) || die "kept takes a check"
            kept "$1" "$index"
        else
            (($# == 2)) || die "fetch takes a check and a directory"
            fetch "$1" "$2" "$index"
        fi
        ;;
    *) sed -n '2,/^set -euo/p' "$0" | sed '$d;s/^# \{0,1\}//' >&2; exit 2 ;;
esac
