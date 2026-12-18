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
# when this tree's copies are its commit's. A compiler is judged by its own crates, the language
# and its std (`crates/lang`), not the toolkit it is built beside: a program by the packages its
# cargo build's graph holds, resolved from the workspace's manifests, which is narrower than
# every crate in `crates` when the only census was that. A check with no cargo build of its own
# names its files by hand. A check whose cargo build this can't resolve takes no kept build: its
# inputs are not known, so a kept build might be of other sources.
#
# A compiler's tests, benches and examples are no part of it: `cargo build --bin` compiles none of
# them, and a package's lib does not read them. A tree whose crates/lang differs only there is the
# kept run's compiler, and comparing them rebuilt it for a test-only edit: commits that add a test
# under `crates/lang/` beside an app's change each cost a full compile of the binary.
check_inputs() {
    local rc=0
    case $1 in
        app-surfaces-tool-x86_64 | session-cli | session-tilolang | app-open-tilolang)
            printf '%s\n' crates/lang apps/tl/session/surface.json apps/tl/migrate-engine/surface.json \
                crates/desktop/device-surfaces/device-surface.json crates/desktop/device-surfaces/views/device_view.tl \
                crates/desktop/settings-sections/published.json crates/desktop/session-core/activity-surface.json \
                'crates/desktop/session/*-surface.json' 'crates/core/workspace-records/*-package.json' \
                'crates/core/tilo-workspace-service/*-surface.json' crates/core/tilo-contact-directory/surface.json \
                crates/core/environment/surface.json crates/core/actions/src/remote/invocations-surface.json \
                crates/services/crash-reports/crash-reports-surface.json crates/services/vision/surface.json \
                crates/ui/ui-graph/components.json Cargo.toml Cargo.lock .cargo vendor \
                ':(exclude)crates/lang/*/tests/**' \
                ':(exclude)crates/lang/*/benches/**' \
                ':(exclude)crates/lang/*/examples/**'
            included_files ;;
        chromium-engine)
            printf '%s\n' scripts/browser crates/engines/chromium-host crates/engines/chromium-blocker ;;
        nested-session-fonts)
            printf '%s\n' crates/ui/ui-core/assets/fonts tools/font-catalog.py ;;
        env-runtime-*)
            printf '%s\n' os tools/ci/publish ;;
        *)
            cargo_inputs "$1" || rc=$?
            case $rc in
                0) return 0 ;;
                1) : ;;
                *) return 1 ;;
            esac
            case $1 in
                session-* | tilolang-runtime | tilo-sh-programs)
                    printf '%s\n' crates Cargo.toml Cargo.lock .cargo vendor ;;
                *) return 1 ;;
            esac ;;
    esac
}

# The files outside `crates/lang` the compiler's own code embeds with `include_str!` or
# `include_bytes!`, a line each: a compiler built from other bytes than these is another program,
# so a tree that changed one builds its own. A path a macro builds from a literal prefix
# (`concat!("../../examples/apps/", $name, "/app.tl")`) is named by that prefix, so a file added
# under it is an input too. `crates/lang` itself is named whole by the caller, so these are the
# paths only the embeds reach.
included_files() {
    python3 - "$tree" <<'PY'
import os, re, sys
root = os.path.abspath(sys.argv[1])
embedding = re.compile(r'include_(?:str|bytes)!\s*\(\s*(concat!\s*\(\s*)?"([^"]+)"')
found = set()
for directory, children, names in os.walk(os.path.join(root, "crates", "lang")):
    # The compiler's tests, benches and examples are no part of its binary.
    children[:] = [child for child in children if child not in ("tests", "benches", "examples")]
    for name in [name for name in names if name.endswith(".rs")]:
        text = open(os.path.join(directory, name), errors="replace").read()
        for match in embedding.finditer(text):
            target = os.path.normpath(os.path.join(directory, match.group(2)))
            relative = os.path.relpath(target, root)
            if not relative.startswith(("..", "crates/lang")) and (
                    match.group(1) or os.path.isfile(target)):
                found.add(relative)
sys.stdout.write("".join(f"{relative}\n" for relative in sorted(found)))
PY
}

# The local packages `check`'s declared `cargo` build links, from `cargo tree`: the graph the
# build's own packages resolve to (their features, and the dev dependencies of a test, an example
# or `--all-targets`), with the root files every compile is keyed by. The workspace's own
# `cargo metadata` is not this: it unifies features across every member, which a build of a few
# packages never does, and would take the whole toolchain for a piece of it. Nothing where the
# check declares no cargo build or names no package: its files are not these.
cargo_inputs() {
    local check=$1
    python3 - "$tree" "$check" <<'PY'
import os, re, subprocess, sys, tomllib

tree, check = sys.argv[1], sys.argv[2]
root = os.path.abspath(tree)


def none():
    raise SystemExit(1)


try:
    manifest = tomllib.load(open(os.path.join(root, "t.toml"), "rb"))
except Exception:
    none()
defs = {c.get("name"): c for c in manifest.get("check", []) if isinstance(c, dict)}
cargo = (defs.get(check) or {}).get("cargo")
if not cargo:
    none()
argv = cargo.split()
sub = argv[0] if argv else ""
packages, features, extra = [], [], []
tests = sub in ("test", "nextest", "bench")
i = 1
while i < len(argv):
    a = argv[i]
    take = lambda: argv[i + 1] if i + 1 < len(argv) else ""
    if a in ("-p", "--package"):
        packages.append(take())
        i += 2
    elif a.startswith("--package="):
        packages.append(a.split("=", 1)[1])
        i += 1
    elif a in ("-F", "--features"):
        features.extend(take().replace(",", " ").split())
        i += 2
    elif a.startswith("--features="):
        features.extend(a.split("=", 1)[1].replace(",", " ").split())
        i += 1
    elif a in ("--all-features", "--no-default-features"):
        extra.append(a)
        i += 1
    elif a in ("--tests", "--examples", "--all-targets", "--benches"):
        tests = True
        i += 1
    else:
        i += 1
if not packages:
    # A cargo build this can't resolve to packages: its inputs are unknown, and no kept build is
    # taken (exit 2, where 1 is a check with no cargo build of its own).
    raise SystemExit(2)
edges = "normal,build,dev" if tests else "normal,build"
command = ["cargo", "tree", "--frozen", "--prefix", "none", "--format", "{p}", "-e", edges]
for p in packages:
    command += ["-p", p]
if features:
    command += ["--features", ",".join(features)]
command += extra
try:
    listed = subprocess.check_output(command, cwd=root, stderr=subprocess.DEVNULL, text=True)
except Exception:
    raise SystemExit(2)
# A package of this checkout prints its path; a registry crate prints none, and is no input here.
path = re.compile(r"\((?:path\+file://)?(/[^)]*)\)")
paths = set()
for line in listed.splitlines():
    m = path.search(line)
    if not m:
        continue
    rel = os.path.relpath(m.group(1), root)
    if rel.startswith(".."):
        continue
    paths.add("Cargo.toml" if rel == "." else rel)
paths.update(["Cargo.toml", "Cargo.lock", "rust-toolchain", "rust-toolchain.toml", ".cargo", "vendor"])
for p in sorted(paths):
    print(p)
PY
}

# Whether this tree's copies of `check`'s inputs (the paths after the index) are `commit`'s. With
# `index`, what the commit stages, as the .tl hook reads it (TILO_KEPT_INDEX names the index where
# the caller's differs from git's default); else the working tree, and a file it has not added is
# a difference too. The paths are worked out once by `kept`, not per commit it weighs.
inputs_match() {
    local commit=$1 index=$2 ios=()
    shift 2
    local -a paths=("$@")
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
    local check=$1 index=$2 commit run paths=()
    ((WAIT != 0)) || return 1
    # The commit must be here for `t test --rev` to name it. A copy of the tree with no git (a t
    # job's) has no history to read, and takes nothing: it cannot say the inputs are the commit's.
    git -C "$tree" rev-parse --is-inside-work-tree >/dev/null 2>&1 || return 1
    # What this tree's copies of its inputs are, worked out once for every commit weighed.
    mapfile -t paths < <(check_inputs "$check")
    ((${#paths[@]})) || return 1
    while IFS= read -r commit; do
        git -C "$tree" cat-file -e "$commit^{commit}" 2>/dev/null || continue
        inputs_match "$commit" "$index" "${paths[@]}" || continue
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
