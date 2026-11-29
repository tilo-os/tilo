#!/usr/bin/env bash
# Write the staged files of the tilolang package DIR under OUT/DIR, as the commit's index holds
# them: the commit hook compiles what it is committing, never an unstaged edit of the same file.
# Reads GIT_INDEX_FILE when the caller set one (a merge's copy), else the worktree's index.
set -euo pipefail
dir=${1:?the package directory, as a path from the repository root}
out=${2:?the directory to write it under}
rm -rf -- "$out/$dir"
mkdir -p -- "$out/$dir"
git ls-files -z -- "$dir" | xargs -0 -r git checkout-index --prefix="$out/" --
