#!/usr/bin/env bash
# Write a compiler's answer for the tilolang package DIR, written from the index under OUT/DIR,
# back where the commit reads it: into the index, and into the working file too when that file has
# no unstaged edit of its own (worktree == index), so the person's next edit builds on what they
# committed.
#
# A file with an unstaged edit is rewritten nowhere: the index keeps what was staged, the working
# file keeps the edit, and the paths are printed on stdout for the caller to name; the exit status
# is 1. The paths after OUT are the caller's own answers (the generated ids lock): each is written
# whatever the working file holds, because there the working file is what is generated, not an edit
# to keep. A file the answer does not change keeps its working edit silently: there is nothing to
# write or to refuse.
# Reads GIT_INDEX_FILE when the caller set one, else the worktree's index.
set -euo pipefail
dir=${1:?the package directory, as a path from the repository root}
out=${2:?the directory the answer was written under}
shift 2
answered=""
for path in "$@"; do answered="$answered$path"$'\n'; done
dirty=""
while IFS= read -r -d '' f; do
    staged=$(git rev-parse -q --verify ":$f" || true)
    wrote=$(git hash-object -w -- "$out/$f")
    if [ "$staged" = "$wrote" ]; then
        continue
    fi
    if ! grep -qxF -- "$f" <<< "$answered" && ! git diff --quiet -- "$f"; then
        dirty="$dirty$f"$'\n'
        continue
    fi
    # The file keeps the mode it is staged with, in the index and on disk: an answer changes
    # what a file says, never whether it runs.
    mode=$(git ls-files -s -- "$f" | cut -d' ' -f1)
    git update-index --cacheinfo "${mode:-100644},$wrote,$f"
    if [ -e "$f" ]; then
        cat -- "$out/$f" > "$f"
    else
        install -D -m 644 -- "$out/$f" "$f"
    fi
done < <(cd "$out" && find "$dir" -type f -print0)
if [ -n "$dirty" ]; then
    printf '%s' "$dirty"
    exit 1
fi
