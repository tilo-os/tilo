#!/usr/bin/env bash
# Main's kept builds, for a checkout that asks t for a check's outputs.
#
# Main warms the checks a session, a stack or a walk starts from (`t.toml`, `on = ["warm"]`), so
# a checkout that starts at a head main built takes them as they are. Main moves faster than a
# warm run builds: its newest head is usually 20-40 commits past the newest head a warm run
# finished, and building there compiles everything above the crates main moved since. These
# commands find, for a check, the newest commit of main it passed at and that run's artifacts,
# so the caller fetches a build main already made instead of making one of its own state.
#
#   dist/dev/kept-builds.sh head CHECK       the newest commit of main CHECK passed at
#   dist/dev/kept-builds.sh kept CHECK       that commit and the run t answers for CHECK there,
#                                            one line: `<commit> <run>`
#   dist/dev/kept-builds.sh fetch CHECK DIR  the kept run's artifacts of CHECK into DIR, as `t
#                                            outputs --run` lists them
#
# Nothing here starts a build: `t test --rev` asks at a commit whose verdict the cache holds, so
# the run it starts is answered at once, and `t outputs --run` reads that run's artifacts. A check
# with no passed head among `COVERAGE` commits of main, a checkout with no t, and a run whose
# artifacts the server dropped exit 1: the caller builds what it otherwise would.
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)
COVERAGE=${TILO_KEPT_COVERAGE:-200}
# How long a fetch through `t outputs --run` may take before the caller builds instead: a kept
# run's artifacts come in seconds, and a run that is building is a head whose answer went.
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

# The newest commit of main `check` has a passing verdict at, from that coverage; nothing where
# the last `COVERAGE` commits have none for it.
head() {
    local check=$1 file
    file=$(coverage_json) || return 1
    python3 - "$file" "$check" <<'PY'
import json, sys
try:
    commits = json.load(open(sys.argv[1])).get("commits", [])
except Exception:
    raise SystemExit(1)
for commit in commits:
    if commit.get("checks", {}).get(sys.argv[2]) is True:
        print(commit["sha"])
        raise SystemExit(0)
raise SystemExit(1)
PY
}

# A run of `check` at `commit` whose answer is t's kept one: `t test --rev` asks at that commit
# and the cache answers, so the run it starts names the artifacts `t outputs --run` reads.
kept() {
    local check=$1 commit run
    commit=$(head "$check") || return 1
    # The commit must be here for `t test --rev` to name it. A copy of the tree with no git (a t
    # job's) has no history to read: it asks all the same, and t's answer is what says.
    if git -C "$repo_root" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
        git -C "$repo_root" cat-file -e "$commit^{commit}" 2>/dev/null \
            || git -C "$repo_root" fetch --quiet origin "$commit" 2>/dev/null || return 1
    fi
    run=$(cd "$repo_root" && t test --rev "$commit" "$check" --detach --json 2>/dev/null \
        | python3 -c 'import json, sys
try: print(json.load(sys.stdin).get("run", ""))
except Exception: print("")' 2>/dev/null) || return 1
    [[ -n $run ]] || return 1
    printf '%s %s\n' "$commit" "$run"
}

# The kept run's artifacts of `check` into `dir`, as `t outputs` writes them and lists them.
fetch() {
    local check=$1 dir=$2 line commit run bound=()
    line=$(kept "$check") || return 1
    read -r commit run <<< "$line"
    [[ -n $commit && -n $run ]] || return 1
    mkdir -p "$dir"
    printf 'kept-builds: %s from main %s (%s)\n' "$check" "$commit" "$run" >&2
    command -v timeout >/dev/null && bound=(timeout "$WAIT")
    (cd "$repo_root" && "${bound[@]}" t outputs --human --run "$run" "$check" --to "$dir")
}

case ${1:-} in
    head) shift; (($# == 1)) || die "head takes a check"; head "$1" ;;
    kept) shift; (($# == 1)) || die "kept takes a check"; kept "$1" ;;
    fetch) shift; (($# == 2)) || die "fetch takes a check and a directory"; fetch "$1" "$2" ;;
    *) sed -n '2,/^set -euo/p' "$0" | sed '$d;s/^# \{0,1\}//' >&2; exit 2 ;;
esac
