#!/usr/bin/env bash
# Write the files the commit stages of the tilolang package DIR under OUT/DIR, for the ids
# generator: the staged files, with a lock that holds the staged lock's entries and the working
# lock's entries it lacks (merge_ids_lock.py). The lock is an input to the generator, not only its
# answer: a declaration's id comes from it, and translations are keyed by that id. A commit that
# stages sources newer than the lock it stages must keep the ids the person's own lock already
# names, or it mints fresh ones and the translations it stages name nothing.
#
# Reads GIT_INDEX_FILE when the caller set one (a merge's copy), else the worktree's index.
set -euo pipefail
dir=${1:?the package directory, as a path from the repository root}
out=${2:?the directory to write it under}
here=$(dirname -- "${BASH_SOURCE[0]}")
bash "$here/staged_package.sh" "$dir" "$out"
root=$(git rev-parse --show-toplevel)
working="$root/$dir/app.ids"
lock="$out/$dir/app.ids"
if [ -f "$working" ] && ! cmp -s -- "$lock" "$working"; then
    python3 "$here/merge_ids_lock.py" "$lock" "$working" > "$lock.merged"
    mv -- "$lock.merged" "$lock"
fi
